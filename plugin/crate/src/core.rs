//! Input checking, thread geometry and command planning. No host calls happen here.
//!
//! Used by the plugin (`guest`) and the `fdm-threads` command line. `tests/fixtures.rs` checks it
//! against the golden fixtures in the repository's `tests/fixtures/`, which began as outputs of the
//! original Python generator. Differences from that generator, all deliberate:
//! - Faces and points can be viewport picks (`[{"type":"face","body":..,"index":..,"point":[..]}]`)
//!   as well as plain `[x, y, z]` points. A pick's body name fills `bolt_body` / `nut_body`.
//! - `diameter` may be left out when the face is a pick: the host reads it from the face.
//! - No document parameters are created (SolidCraft rejects expressions in a thread
//!   designation, so they could never drive a thread). The fit table lives in user settings.
//! - The coupon also takes `clearance_start`, `clearance_step` and `count`, because the
//!   SolidCraft dialog cannot draw a plain number list.

use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

// ---------------------------------------------------------------------------------------------
// Errors and settings
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct InputError {
    pub field: String,
    pub reason: String,
}

impl InputError {
    pub fn new(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            reason: reason.into(),
        }
    }
}

type R<T> = Result<T, InputError>;

pub const FITS: [&str; 3] = ["press", "snug", "free"];

/// The fit table and printer. Stored per user (`user-storage`), not in the design.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub press: f64,
    pub snug: f64,
    pub free: f64,
    pub angle: f64,
    pub pitch: f64,
    pub nozzle: f64,
    pub layer: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            press: 0.10,
            snug: 0.20,
            free: 0.30,
            angle: 80.0,
            pitch: 3.0,
            nozzle: 0.4,
            layer: 0.2,
        }
    }
}

impl Settings {
    pub fn clearance(&self, fit: &str) -> f64 {
        match fit {
            "press" => self.press,
            "free" => self.free,
            _ => self.snug,
        }
    }

    fn set_clearance(&mut self, fit: &str, v: f64) {
        match fit {
            "press" => self.press = v,
            "free" => self.free = v,
            _ => self.snug = v,
        }
    }

    /// The shape of `thread_settings.json` and the user-storage record. Unknown or bad values
    /// fall back to the defaults, so a damaged store never blocks the plugin.
    pub fn from_json(v: &Value) -> Self {
        let mut s = Settings::default();
        let num = |x: &Value| x.as_f64().filter(|f| f.is_finite() && *f >= 0.0);
        if let Some(c) = v.get("clearance") {
            for fit in FITS {
                if let Some(f) = c.get(fit).and_then(num) {
                    s.set_clearance(fit, f);
                }
            }
        }
        for (k, slot) in [
            ("angle", &mut s.angle),
            ("pitch", &mut s.pitch),
            ("nozzle", &mut s.nozzle),
            ("layer", &mut s.layer),
        ] {
            if let Some(f) = v.get(k).and_then(num).filter(|f| *f > 0.0) {
                *slot = f;
            }
        }
        s
    }

    pub fn to_json(&self) -> Value {
        json!({
            "clearance": {"press": self.press, "snug": self.snug, "free": self.free},
            "angle": self.angle, "pitch": self.pitch, "nozzle": self.nozzle, "layer": self.layer
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Input table: drives validation here and the manifest's input schemas (manifest.rs)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Number,
    Integer,
    /// A number, or an expression string passed through to SolidCraft.
    NumExpr,
    Enum(&'static [&'static str]),
    Bool,
    Str,
    /// A plain [x, y, z] point or a viewport pick of one of these categories.
    Pick(&'static [&'static str]),
    Axis,
    NumberList,
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub default: Option<&'static str>,
    pub gt: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub title: &'static str,
    pub unit: Option<&'static str>,
    pub desc: Option<&'static str>,
    /// Accepted from programs but left out of the manifest (the dialog cannot draw it).
    pub hidden: bool,
}

const fn f(name: &'static str, kind: Kind, title: &'static str) -> Field {
    Field {
        name,
        kind,
        required: false,
        default: None,
        gt: None,
        min: None,
        max: None,
        title,
        unit: None,
        desc: None,
        hidden: false,
    }
}
impl Field {
    const fn req(mut self) -> Self {
        self.required = true;
        self
    }
    const fn def(mut self, d: &'static str) -> Self {
        self.default = Some(d);
        self
    }
    const fn gt(mut self, v: f64) -> Self {
        self.gt = Some(v);
        self
    }
    const fn min(mut self, v: f64) -> Self {
        self.min = Some(v);
        self
    }
    const fn max(mut self, v: f64) -> Self {
        self.max = Some(v);
        self
    }
    const fn mm(mut self) -> Self {
        self.unit = Some("mm");
        self
    }
    const fn desc(mut self, d: &'static str) -> Self {
        self.desc = Some(d);
        self
    }
    const fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
}

const FACE: &[&str] = &["face"];
const EDGE_FACE: &[&str] = &["edge", "face"];
const FIT_ENUM: &[&str] = &["press", "snug", "free"];
const HAND_ENUM: &[&str] = &["right", "left"];

const DIAMETER: Field = f("diameter", Kind::Number, "Diameter")
    .gt(0.0)
    .mm()
    .desc("Nominal major diameter. Leave empty to read it from the picked face.");
const PITCH: Field = f("pitch", Kind::Number, "Pitch")
    .gt(0.0)
    .mm()
    .desc("Empty: your default pitch (thread_settings).");
const ANGLE: Field = f("angle", Kind::Number, "Thread angle (deg)")
    .min(20.0)
    .max(90.0)
    .desc("Included flank angle. 60 to 90 prints well. Empty: your default angle.");
const FIT: Field = f("fit", Kind::Enum(FIT_ENUM), "Fit").def("\"snug\"");
const CLEARANCE: Field = f("clearance_mm", Kind::Number, "Clearance override")
    .min(0.0)
    .max(2.0)
    .mm()
    .desc("Overrides the fit. Applied to the diameter of each part.");
const HAND: Field = f("hand", Kind::Enum(HAND_ENUM), "Hand").def("\"right\"");
const STARTS: Field = f("starts", Kind::Integer, "Starts")
    .min(1.0)
    .max(8.0)
    .def("1");
const PRINT_AXIS: Field = f("print_axis", Kind::Axis, "Print axis")
    .def("\"Z\"")
    .desc("Build direction, for the overhang warning.");
const THREAD_AXIS: Field = f("thread_axis", Kind::Axis, "Thread axis")
    .def("\"Z\"")
    .desc("Thread axis in the design (X, Y, Z or [x, y, z]). Defaults to the picked face's cylinder axis when available.");
const PLAN_ONLY: Field = f("plan_only", Kind::Bool, "Plan only")
    .def("false")
    .desc("Validate and return the planned SolidCraft commands without modifying the design (pass commands to batch with dry_run: true to preview).");
const RELIEF: Field = f("relief", Kind::Bool, "Relieve plain bore")
    .def("false")
    .desc("Cut the untapped section of a partial bore to diameter + 2*clearance so a plain bolt shank clears it.");

pub const PRINTED_THREAD: &[Field] = &[
    f("face", Kind::Pick(FACE), "Face").req().desc("The cylindrical face of the shaft or hole."),
    f("kind", Kind::Enum(&["external", "internal"]), "Kind").req(),
    f("length", Kind::NumExpr, "Length").gt(0.0).mm().desc("Empty: the whole face."),
    DIAMETER, PITCH, ANGLE, FIT, CLEARANCE, HAND, STARTS, PRINT_AXIS, THREAD_AXIS,
    f("tip", Kind::Enum(&["none", "start", "both"]), "Chamfered tip").desc("Empty: start for external, none for internal."),
    f("chamfer_depth", Kind::NumExpr, "Chamfer depth").min(0.0).mm(),
    f("to_bottom", Kind::Bool, "Run to the floor").desc("Blind hole: the thread runs to the bottom."),
    f("ease_out", Kind::NumExpr, "Ease out").mm(),
    f("from", Kind::Pick(EDGE_FACE), "Start from").desc("A point near the end the thread starts at. Needed with offset, or when that end is not free."),
    f("offset", Kind::NumExpr, "Phase offset").mm().desc("Shifts the helix along the axis. Needs Start from."),
    RELIEF,
    f("name", Kind::Str, "Feature name"),
    f("use_selection", Kind::Bool, "Use current selection")
        .def("false")
        .desc("Read the face from SolidCraft's current selection (selection.get) when face is omitted."),
    PLAN_ONLY,
];

pub const THREAD_PAIR: &[Field] = &[
    f("bolt_face", Kind::Pick(FACE), "Bolt face").req(),
    f("nut_face", Kind::Pick(FACE), "Nut bore")
        .desc("The nut's bore. Give this or a tapped hole position."),
    f("bolt_body", Kind::Str, "Bolt body").desc("Empty: taken from the bolt pick."),
    f("nut_body", Kind::Str, "Nut body").desc("Empty: taken from the nut pick."),
    f("hole_position", Kind::Pick(FACE), "Tapped hole position")
        .desc("The hole centre on its entry face."),
    f("depth", Kind::NumExpr, "Hole depth").gt(0.0).mm(),
    f("length", Kind::NumExpr, "Thread length")
        .gt(0.0)
        .mm()
        .desc("Empty: the whole face."),
    f("from", Kind::Pick(EDGE_FACE), "Start from")
        .desc("A point near the end a partial thread starts at (on the nut bore, or on the bolt with hole_position)."),
    RELIEF,
    DIAMETER,
    PITCH,
    ANGLE,
    FIT,
    CLEARANCE,
    HAND,
    STARTS,
    PRINT_AXIS,
    THREAD_AXIS,
    f("name", Kind::Str, "Base name").desc("' bolt' and ' nut' are appended."),
    f("check", Kind::Bool, "Check clearance")
        .def("true")
        .desc("Run inspect.clearance on the two bodies afterwards."),
    f("use_selection", Kind::Bool, "Use current selection")
        .def("false")
        .desc("Read bolt_face (and nut_face if 2 faces are selected) from SolidCraft's current selection when omitted."),
    PLAN_ONLY,
    f("align_phase", Kind::Bool, "Align helix phase")
        .def("true")
        .desc("For a coaxial bolt and nut, shift the start offset so bolt crests sit centred in nut grooves."),
];

pub const THREAD_COUPON: &[Field] = &[
    f("diameter", Kind::Number, "Diameter")
        .gt(0.0)
        .mm()
        .def("12.0"),
    f("pitch", Kind::Number, "Pitch").gt(0.0).mm(),
    f("angle", Kind::Number, "Thread angle (deg)")
        .min(20.0)
        .max(90.0),
    f("clearances", Kind::NumberList, "Clearances").hidden(),
    f("length", Kind::Number, "Bolt length")
        .gt(0.0)
        .mm()
        .def("12.0"),
    f("nut_height", Kind::Number, "Nut height")
        .gt(0.0)
        .mm()
        .def("8.0"),
    f("wall", Kind::Number, "Wall")
        .gt(0.0)
        .mm()
        .def("4.0")
        .desc("Nut wall and bolt head overhang."),
    f("gap", Kind::Number, "Gap")
        .min(0.0)
        .mm()
        .def("6.0")
        .desc("Space between parts."),
    f("origin", Kind::Pick(FACE), "Origin")
        .def("[0.0, 0.0, 0.0]")
        .desc("Where the first bolt goes. Empty: the origin."),
    f("labels", Kind::Enum(&["names"]), "Labels")
        .def("\"names\"")
        .hidden(),
    f("hand", Kind::Enum(HAND_ENUM), "Hand").def("\"right\""),
    PRINT_AXIS,
    f("clearance_start", Kind::Number, "First clearance")
        .min(0.0)
        .max(2.0)
        .mm()
        .def("0.05"),
    f("clearance_step", Kind::Number, "Clearance step")
        .gt(0.0)
        .max(1.0)
        .mm()
        .def("0.05"),
    f("count", Kind::Integer, "Pairs")
        .min(1.0)
        .max(20.0)
        .def("7"),
    PLAN_ONLY,
];

pub const THREAD_SETTINGS: &[Field] = &[
    f("action", Kind::Enum(&["read", "update"]), "Action").def("\"read\""),
    f("press", Kind::Number, "Press clearance")
        .min(0.0)
        .max(2.0)
        .mm(),
    f("snug", Kind::Number, "Snug clearance")
        .min(0.0)
        .max(2.0)
        .mm(),
    f("free", Kind::Number, "Free clearance")
        .min(0.0)
        .max(2.0)
        .mm(),
    f("angle", Kind::Number, "Default angle (deg)")
        .min(20.0)
        .max(90.0),
    f("pitch", Kind::Number, "Default pitch").gt(0.0).mm(),
    f("nozzle", Kind::Number, "Nozzle").gt(0.0).mm(),
    f("layer", Kind::Number, "Layer height").gt(0.0).mm(),
];

pub const ENTRIES: &[(&str, &[Field])] = &[
    ("printed_thread", PRINTED_THREAD),
    ("thread_pair", THREAD_PAIR),
    ("thread_coupon", THREAD_COUPON),
    ("thread_settings", THREAD_SETTINGS),
];

pub fn fields(entry: &str) -> R<&'static [Field]> {
    ENTRIES
        .iter()
        .find(|(n, _)| *n == entry)
        .map(|(_, f)| *f)
        .ok_or_else(|| {
            let names: Vec<&str> = ENTRIES.iter().map(|(n, _)| *n).collect();
            InputError::new(
                "entry",
                format!("unknown entry '{entry}', expected one of {names:?}"),
            )
        })
}

/// A pick's extra information, beside its point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickRef {
    pub body: Option<String>,
    pub index: Option<i64>,
}

pub struct Params {
    pub v: Map<String, Value>,
    pub picks: HashMap<String, PickRef>,
    /// Keys explicitly provided by the caller (non-null), distinct from filled defaults.
    pub explicit: HashSet<String>,
}

impl Params {
    fn get(&self, k: &str) -> Option<&Value> {
        self.v.get(k).filter(|v| !v.is_null())
    }
    fn f64(&self, k: &str) -> Option<f64> {
        self.get(k).and_then(Value::as_f64)
    }
    fn str_or<'a>(&'a self, k: &str, d: &'a str) -> &'a str {
        self.get(k).and_then(Value::as_str).unwrap_or(d)
    }
}

fn check_range(name: &str, v: f64, fs: &Field) -> R<()> {
    if let Some(g) = fs.gt {
        if !(v > g) {
            return Err(InputError::new(
                name,
                format!("must be > {}, got {}", num_txt(g), num_txt(v)),
            ));
        }
    }
    if let Some(m) = fs.min {
        if v < m {
            return Err(InputError::new(
                name,
                format!("must be >= {}, got {}", num_txt(m), num_txt(v)),
            ));
        }
    }
    if let Some(m) = fs.max {
        if v > m {
            return Err(InputError::new(
                name,
                format!("must be <= {}, got {}", num_txt(m), num_txt(v)),
            ));
        }
    }
    Ok(())
}

fn num_txt(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn finite_num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}

fn as_point(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    Some([finite_num(&a[0])?, finite_num(&a[1])?, finite_num(&a[2])?])
}

/// `[x,y,z]`, a pick object, or a one-item list of picks -> (point, pick info).
/// Accepts `type` or `kind` (as `selection.get` returns), and allows omitting both when a point
/// is supplied directly (e.g. `{"body": "Shaft", "index": 0, "point": [x, y, z]}`).
fn parse_pick(name: &str, v: &Value, accept: &[&str]) -> R<([f64; 3], PickRef)> {
    if let Some(p) = as_point(v) {
        return Ok((p, PickRef::default()));
    }
    let item = match v {
        Value::Array(a) if a.len() == 1 => &a[0],
        Value::Object(_) => v,
        _ => {
            return Err(InputError::new(
                name,
                format!(
                    "expected [x, y, z] in mm or one picked {}, got {v}",
                    accept.join("/")
                ),
            ))
        }
    };
    let explicit_kind = item
        .get("type")
        .or_else(|| item.get("kind"))
        .and_then(Value::as_str);
    if let Some(t) = explicit_kind {
        if !accept.contains(&t) {
            return Err(InputError::new(
                name,
                format!("expected a picked {}, got {t:?}", accept.join(" or ")),
            ));
        }
    }
    let point = item
        .get("point")
        .or_else(|| {
            if accept.contains(&"face") {
                item.get("face")
            } else {
                None
            }
        })
        .and_then(as_point)
        .ok_or_else(|| InputError::new(name, "the pick has no point [x, y, z]"))?;
    let body = item.get("body").and_then(Value::as_str).map(String::from);
    let index = item.get("index").and_then(Value::as_i64);
    Ok((point, PickRef { body, index }))
}

pub fn axis(name: &str, v: &Value) -> R<[f64; 3]> {
    if let Some(s) = v.as_str() {
        let key = s.trim().to_uppercase();
        let key = key.trim_start_matches('+');
        return match key {
            "X" => Ok([1.0, 0.0, 0.0]),
            "Y" => Ok([0.0, 1.0, 0.0]),
            "Z" => Ok([0.0, 0.0, 1.0]),
            _ => Err(InputError::new(
                name,
                format!("expected X, Y, Z or [x,y,z], got '{s}'"),
            )),
        };
    }
    if let Some(p) = as_point(v) {
        let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        if n == 0.0 {
            return Err(InputError::new(name, "vector must be non-zero"));
        }
        return Ok([p[0] / n, p[1] / n, p[2] / n]);
    }
    Err(InputError::new(
        name,
        format!("expected X, Y, Z or [x,y,z], got {v}"),
    ))
}

/// Check params against an entry's table and fill defaults. Errors name the bad input.
pub fn validate(entry: &str, params: &Value) -> R<Params> {
    let spec = fields(entry)?;
    let obj = params
        .as_object()
        .ok_or_else(|| InputError::new("params", "must be a JSON object"))?;
    let known: HashSet<&str> = spec.iter().map(|f| f.name).collect();
    let unknown: BTreeSet<&str> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| !known.contains(k))
        .collect();
    if let Some(k) = unknown.iter().next() {
        let mut allowed: Vec<&str> = known.into_iter().collect();
        allowed.sort();
        return Err(InputError::new(
            *k,
            format!("unknown input for {entry}; allowed: {allowed:?}"),
        ));
    }
    let mut out = Params {
        v: Map::new(),
        picks: HashMap::new(),
        explicit: HashSet::new(),
    };
    for fs in spec {
        let name = fs.name;
        let raw = obj.get(name).filter(|v| !v.is_null());
        let Some(v) = raw else {
            if fs.required {
                // Report which keys arrived so stripped or mis-nested envelopes are obvious.
                let reason = if matches!(fs.kind, Kind::Pick(_)) {
                    let mut received: Vec<&str> = obj.keys().map(String::as_str).collect();
                    received.sort();
                    if received.is_empty() {
                        "required (received no keys; in SolidCraft call_command, pass entry inputs inside {\"approval\": \"...\", \"params\": {...}})".into()
                    } else {
                        format!("required (received: {})", received.join(", "))
                    }
                } else {
                    "required".into()
                };
                return Err(InputError::new(name, reason));
            }
            if let Some(d) = fs.default {
                out.v
                    .insert(name.into(), serde_json::from_str(d).expect("valid default"));
            }
            continue;
        };
        let v = match fs.kind {
            Kind::Number => {
                let n = finite_num(v)
                    .ok_or_else(|| InputError::new(name, format!("expected a number, got {v}")))?;
                check_range(name, n, fs)?;
                json!(n)
            }
            Kind::Integer => {
                let n = v.as_i64().ok_or_else(|| {
                    InputError::new(name, format!("expected an integer, got {v}"))
                })?;
                check_range(name, n as f64, fs)?;
                json!(n)
            }
            Kind::NumExpr => {
                if let Some(n) = finite_num(v) {
                    check_range(name, n, fs)?;
                    json!(n)
                } else if v.as_str().is_some_and(|s| !s.trim().is_empty()) {
                    v.clone()
                } else {
                    return Err(InputError::new(
                        name,
                        format!("expected a number or expression string, got {v}"),
                    ));
                }
            }
            Kind::Enum(opts) => {
                if !v.as_str().is_some_and(|s| opts.contains(&s)) {
                    return Err(InputError::new(
                        name,
                        format!("expected one of {opts:?}, got {v}"),
                    ));
                }
                v.clone()
            }
            Kind::Bool => {
                if !v.is_boolean() {
                    return Err(InputError::new(
                        name,
                        format!("expected true/false, got {v}"),
                    ));
                }
                v.clone()
            }
            Kind::Str => {
                if !v.as_str().is_some_and(|s| !s.trim().is_empty()) {
                    return Err(InputError::new(name, "expected a non-empty string"));
                }
                v.clone()
            }
            Kind::Pick(accept) => {
                let (p, pick) = parse_pick(name, v, accept)?;
                out.picks.insert(name.into(), pick);
                json!(p)
            }
            Kind::Axis => {
                axis(name, v)?;
                v.clone()
            }
            Kind::NumberList => {
                let ok = v.as_array().filter(|a| !a.is_empty()).and_then(|a| {
                    a.iter()
                        .map(|x| finite_num(x).filter(|n| (0.0..=2.0).contains(n)))
                        .collect::<Option<Vec<f64>>>()
                });
                json!(ok.ok_or_else(|| InputError::new(
                    name,
                    "expected a non-empty list of numbers in 0..2 mm"
                ))?)
            }
        };
        out.explicit.insert(name.into());
        out.v.insert(name.into(), v);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------------------------

/// 19.8 -> "19.8", 20.0 -> "20", 0.05 -> "0.05" (4 decimals at most).
pub fn fmt(x: f64) -> String {
    let r = (x * 10000.0).round() / 10000.0;
    let s = format!("{r:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.into()
    }
}

fn round(x: f64, places: i32) -> f64 {
    let m = 10f64.powi(places);
    (x * m).round() / m
}

#[derive(Debug, Clone, Copy)]
pub struct Profile {
    pub major_d: f64,
    pub pitch_d: f64,
    pub minor_d: f64,
    pub depth: f64,
}

/// ISO 68-1 basic profile generalised to any angle. Verified against SolidCraft's
/// `Custom <d>x<P>x<angle>` threads: crest flat P/8, root flat P/4.
pub fn profile(d: f64, pitch: f64, angle: f64) -> Profile {
    let h = pitch / (2.0 * (angle.to_radians() / 2.0).tan());
    Profile {
        major_d: d,
        pitch_d: d - 0.75 * h,
        minor_d: d - 1.25 * h,
        depth: 0.625 * h,
    }
}

/// Worst flank overhang from vertical: 90 - |a/2 - phi|, phi = angle between the axes.
pub fn overhang_deg(angle: f64, thread_axis: [f64; 3], print_axis: [f64; 3]) -> f64 {
    let dot = (thread_axis[0] * print_axis[0]
        + thread_axis[1] * print_axis[1]
        + thread_axis[2] * print_axis[2])
        .abs();
    let phi = dot.min(1.0).acos().to_degrees();
    90.0 - (angle / 2.0 - phi).abs()
}

// ---------------------------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------------------------

/// Cylinder geometry read from SolidCraft's `model.faces` for a picked cylindrical face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CylinderFace {
    pub origin: [f64; 3],
    pub axis: [f64; 3],
    pub radius: f64,
    pub centroid: [f64; 3],
    pub area: f64,
}

/// What planning needs from SolidCraft. The guest reads the model; tests stub it.
pub trait Model {
    /// Diameter of the cylindrical face a pick names, if it can be read.
    fn face_diameter(&mut self, body: &str, index: i64, point: [f64; 3]) -> Option<f64>;

    /// Resolves a face reference (`body` + face `name`, e.g. `"Shaft"` / `"F1:side"`) to
    /// `(index, point)` using `model.faces`, so string/geometry-ref picks work without a point.
    fn resolve_face_ref(&mut self, _body: &str, _face_name: &str) -> Option<(i64, [f64; 3])> {
        None
    }

    /// Returns currently selected face picks (`selection.get`) for `use_selection: true`.
    fn selected_faces(&mut self) -> Vec<Value> {
        Vec::new()
    }

    /// Unit axis vector of the cylindrical face a pick names, if it can be read.
    fn face_axis(&mut self, _body: &str, _index: i64, _point: [f64; 3]) -> Option<[f64; 3]> {
        None
    }

    /// Full cylinder geometry of a picked face, if it can be read.
    fn face_cylinder(&mut self, _body: &str, _index: i64, _point: [f64; 3]) -> Option<CylinderFace> {
        None
    }
}

/// A model that knows nothing: diameters must be given.
pub struct NoModel;
impl Model for NoModel {
    fn face_diameter(&mut self, _: &str, _: i64, _: [f64; 3]) -> Option<f64> {
        None
    }
}

pub struct Plan {
    /// `{"command": id, "params": {...}}`, run in order as one undo step.
    pub commands: Vec<Value>,
    pub result: Value,
}

struct Ctx<'a> {
    s: &'a Settings,
    commands: Vec<Value>,
    names: HashSet<String>,
}

impl Ctx<'_> {
    fn name(&mut self, base: &str) -> String {
        let mut n = base.to_string();
        let mut i = 2;
        while self.names.contains(&n) {
            n = format!("{base} #{i}");
            i += 1;
        }
        self.names.insert(n.clone());
        n
    }
    fn cmd(&mut self, id: &str, params: Value) {
        self.commands.push(json!({"command": id, "params": params}));
    }
}

/// Inputs shared by the thread builders, after defaults.
#[derive(Clone)]
struct ThreadIn {
    d: f64,
    pitch: Option<f64>,
    angle: Option<f64>,
    fit: String,
    clearance_mm: Option<f64>,
    hand: String,
    starts: i64,
    print_axis: Value,
    thread_axis: Value,
}

impl ThreadIn {
    fn from(p: &Params, d: f64) -> Self {
        ThreadIn {
            d,
            pitch: p.f64("pitch"),
            angle: p.f64("angle"),
            fit: p.str_or("fit", "snug").into(),
            clearance_mm: p.f64("clearance_mm"),
            hand: p.str_or("hand", "right").into(),
            starts: p.get("starts").and_then(Value::as_i64).unwrap_or(1),
            print_axis: p.get("print_axis").cloned().unwrap_or(json!("Z")),
            thread_axis: p.get("thread_axis").cloned().unwrap_or(json!("Z")),
        }
    }
}

struct Resolved {
    pitch: f64,
    angle: f64,
    c: f64,
    fit_label: String,
    warnings: Vec<String>,
}

fn resolve(s: &Settings, t: &ThreadIn) -> Resolved {
    let pitch = t.pitch.unwrap_or(s.pitch);
    let angle = t.angle.unwrap_or(s.angle);
    let (c, fit_label) = match t.clearance_mm {
        Some(c) => (c, format!("c{}", fmt(c))),
        None => (s.clearance(&t.fit), t.fit.clone()),
    };
    let mut w = Vec::new();
    let min_pitch = 5.0 * s.nozzle;
    if pitch < min_pitch {
        w.push(format!(
            "pitch {} mm is below {} mm (5x the {} mm nozzle): flanks will not resolve cleanly; use >= {} mm",
            fmt(pitch), fmt(min_pitch), fmt(s.nozzle), fmt(min_pitch)
        ));
    }
    if !(60.0..=90.0).contains(&angle) {
        w.push(format!(
            "angle {} deg is outside the recommended 60..90 deg",
            fmt(angle)
        ));
    }
    if t.starts > 1 {
        w.push(format!(
            "{} starts: lead = {} mm per turn",
            t.starts,
            fmt(t.starts as f64 * pitch)
        ));
    }
    if t.starts > 4 {
        w.push("more than 4 starts: shallow helix angle limits holding strength".into());
    }
    if c == 0.0 {
        w.push("clearance is 0: printed parts will likely fuse or bind".into());
    }
    Resolved {
        pitch,
        angle,
        c,
        fit_label,
        warnings: w,
    }
}

fn designation(d: f64, c: f64, sign: f64, pitch: f64, angle: f64) -> String {
    format!("Custom {}x{}x{}", fmt(d + sign * c), fmt(pitch), fmt(angle))
}

fn thread_result(
    s: &Settings,
    feature: &str,
    kind: &str,
    t: &ThreadIn,
    r: &Resolved,
    sign: f64,
    extra: Vec<String>,
) -> R<Value> {
    let prof = profile(t.d + sign * r.c, r.pitch, r.angle);
    let mut w = r.warnings.clone();
    w.extend(extra);
    if prof.minor_d <= 0.0 {
        return Err(InputError::new(
            "diameter",
            format!(
                "{} mm is too small for pitch {} mm at {} deg (minor diameter <= 0)",
                fmt(t.d),
                fmt(r.pitch),
                fmt(r.angle)
            ),
        ));
    }
    if prof.depth < 2.0 * s.nozzle {
        w.push(format!(
            "thread depth {} mm is under 2 nozzle widths; increase pitch or reduce angle",
            fmt(prof.depth)
        ));
    }
    let oh = overhang_deg(
        r.angle,
        axis("thread_axis", &t.thread_axis)?,
        axis("print_axis", &t.print_axis)?,
    );
    if oh > 60.0 {
        w.push(format!("flank overhang {} deg from vertical: poor; increase angle or print with the thread axis horizontal", fmt(oh)));
    } else if oh > 50.0 {
        w.push(format!(
            "flank overhang {} deg from vertical: marginal",
            fmt(oh)
        ));
    }
    Ok(json!({
        "feature": feature,
        "kind": kind,
        "major_d": round(prof.major_d, 4),
        "minor_d": round(prof.minor_d, 4),
        "pitch_d": round(prof.pitch_d, 4),
        "thread_depth": round(prof.depth, 4),
        "pitch": r.pitch,
        "angle": r.angle,
        "clearance_mm": r.c,
        "clearance_source": "baked",
        "overhang_deg": round(oh, 2),
        "warnings": w,
    }))
}

/// One `solid.thread`. `opt` holds the pass-through keys (length, tip, from, offset, ...).
fn printed_thread(
    ctx: &mut Ctx,
    face: Value,
    external: bool,
    t: &ThreadIn,
    name: Option<String>,
    opt: &Map<String, Value>,
) -> R<Value> {
    let sign = if external { -1.0 } else { 1.0 };
    let r = resolve(ctx.s, t);
    let base = name.unwrap_or_else(|| {
        format!(
            "M{}x{} {} thread ({})",
            fmt(t.d),
            fmt(r.pitch),
            r.fit_label,
            if external { "ext" } else { "int" }
        )
    });
    let feature = ctx.name(&base);
    let tip = opt
        .get("tip")
        .and_then(Value::as_str)
        .unwrap_or(if external { "start" } else { "none" });
    let mut tp = Map::new();
    tp.insert("face".into(), face);
    tp.insert("series".into(), json!("custom"));
    tp.insert(
        "designation".into(),
        json!(designation(t.d, r.c, sign, r.pitch, r.angle)),
    );
    tp.insert("modeled".into(), json!(true));
    tp.insert("hand".into(), json!(t.hand));
    tp.insert("starts".into(), json!(t.starts));
    tp.insert("tip".into(), json!(tip));
    tp.insert("name".into(), json!(feature));
    for k in [
        "length",
        "chamfer_depth",
        "to_bottom",
        "ease_out",
        "from",
        "offset",
    ] {
        if let Some(v) = opt.get(k).filter(|v| !v.is_null()) {
            tp.insert(k.into(), v.clone());
        }
    }
    ctx.cmd("solid.thread", Value::Object(tp));
    let mut extra = Vec::new();
    if !external && opt.get("to_bottom").map_or(true, Value::is_null) {
        extra.push("internal thread: set to_bottom=true if this is a blind hole".into());
    }
    thread_result(
        ctx.s,
        &feature,
        if external { "external" } else { "internal" },
        t,
        &r,
        sign,
        extra,
    )
}

/// The drill `solid.hole` accepts for a custom thread: the minor diameter rounded to the nearest
/// 0.001 mm. SolidCraft refuses anything else (M12.05x1.75x80, minor 10.74652, takes 10.747).
pub fn drill_diameter(minor: f64) -> f64 {
    (minor * 1000.0).round() / 1000.0
}

/// A modeled tapped hole (`solid.hole`), drilled at the thread's minor diameter.
/// When `thread_depth` is given and `relief_cb` is `Some(cb_depth)`, relieves the top `cb_depth`
/// section as a counterbore at `d + 2*c` so a plain bolt shank clears the untapped entry.
fn tapped_hole(
    ctx: &mut Ctx,
    position: Value,
    depth: Option<Value>,
    thread_depth: Option<Value>,
    relief_cb: Option<f64>,
    t: &ThreadIn,
    base: &str,
) -> R<Value> {
    let r = resolve(ctx.s, t);
    let feature = ctx.name(base);
    let minor = profile(t.d + r.c, r.pitch, r.angle).minor_d;
    let mut hp = Map::new();
    hp.insert("position".into(), position);
    hp.insert("diameter".into(), json!(drill_diameter(minor)));
    hp.insert(
        "thread".into(),
        json!(designation(t.d, r.c, 1.0, r.pitch, r.angle)),
    );
    hp.insert("modeled".into(), json!(true));
    hp.insert("name".into(), json!(feature));
    // solid.hole takes `hand` but ignores `starts`, so a multi-start tapped hole is refused.
    if t.starts != 1 {
        return Err(InputError::new(
            "starts",
            "a tapped hole has one start; thread a nut bore (nut_face) for more",
        ));
    }
    if t.hand != "right" {
        hp.insert("hand".into(), json!(t.hand));
    }
    if let Some(d) = depth {
        hp.insert("depth".into(), d);
    }
    if let Some(cb_depth) = relief_cb {
        hp.insert("type".into(), json!("counterbore"));
        hp.insert("cb_diameter".into(), json!(round(t.d + 2.0 * r.c, 4)));
        hp.insert("cb_depth".into(), json!(round(cb_depth, 4)));
    } else if let Some(td) = thread_depth {
        hp.insert("thread_depth".into(), td);
    }
    ctx.cmd("solid.hole", Value::Object(hp));
    thread_result(ctx.s, &feature, "internal", t, &r, 1.0, Vec::new())
}

/// Reads cylinder geometry for a picked face when `body` and `index` are present.
fn pick_cylinder(p: &Params, model: &mut dyn Model, face_key: &str) -> Option<CylinderFace> {
    let pick = p.picks.get(face_key)?;
    let (body, index) = (pick.body.as_deref()?, pick.index?);
    let point = p.get(face_key).and_then(as_point).unwrap_or([0.0; 3]);
    model.face_cylinder(body, index, point)
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    dot3(d, d)
}

/// Emits `solid.cylinder` cut(s) on the untapped section(s) of a partially threaded internal bore
/// so a plain bolt shank clears the bore instead of colliding with the thread's minor diameter.
fn emit_bore_relief(
    ctx: &mut Ctx,
    cyl: CylinderFace,
    body: &str,
    d: f64,
    c: f64,
    from: Option<[f64; 3]>,
    offset: Option<f64>,
    length: Option<f64>,
    base_name: &str,
) -> Option<Value> {
    let n = dot3(cyl.axis, cyl.axis).sqrt();
    if n <= 1e-12 || cyl.radius <= 0.0 || cyl.area <= 0.0 {
        return None;
    }
    let u = [cyl.axis[0] / n, cyl.axis[1] / n, cyl.axis[2] / n];
    let bore_len = cyl.area / (2.0 * std::f64::consts::PI * cyl.radius);
    let p0 = [
        cyl.centroid[0] - (bore_len / 2.0) * u[0],
        cyl.centroid[1] - (bore_len / 2.0) * u[1],
        cyl.centroid[2] - (bore_len / 2.0) * u[2],
    ];
    let p1 = [
        cyl.centroid[0] + (bore_len / 2.0) * u[0],
        cyl.centroid[1] + (bore_len / 2.0) * u[1],
        cyl.centroid[2] + (bore_len / 2.0) * u[2],
    ];
    let (p_start, dir) = match from {
        Some(fp) if dist2(fp, p1) < dist2(fp, p0) => (p1, [-u[0], -u[1], -u[2]]),
        _ => (p0, u),
    };
    let relief_d = round(d + 2.0 * c, 4);
    let off = offset.unwrap_or(0.0);
    let mut sections = Vec::new();
    let pt_at = |s: f64| -> [f64; 3] {
        [
            round(p_start[0] + s * dir[0], 4),
            round(p_start[1] + s * dir[1], 4),
            round(p_start[2] + s * dir[2], 4),
        ]
    };
    if off > 1e-4 {
        let h = round(off.min(bore_len), 4);
        let feat = ctx.name(&format!("{base_name} entry relief"));
        ctx.cmd(
            "solid.cylinder",
            json!({
                "base": pt_at(0.0),
                "axis": [round(dir[0], 6), round(dir[1], 6), round(dir[2], 6)],
                "diameter": relief_d,
                "height": h,
                "operation": "cut",
                "targets": [body],
                "name": feat,
            }),
        );
        sections.push(json!({"feature": feat, "length_mm": h}));
    }
    if let Some(len) = length {
        let end_s = off + len;
        if end_s < bore_len - 1e-4 {
            let rem = round(bore_len - end_s, 4);
            let feat = ctx.name(&format!("{base_name} bore relief"));
            ctx.cmd(
                "solid.cylinder",
                json!({
                    "base": pt_at(end_s),
                    "axis": [round(dir[0], 6), round(dir[1], 6), round(dir[2], 6)],
                    "diameter": relief_d,
                    "height": rem,
                    "operation": "cut",
                    "targets": [body],
                    "name": feat,
                }),
            );
            sections.push(json!({"feature": feat, "length_mm": rem}));
        }
    }
    (!sections.is_empty()).then(|| {
        json!({
            "diameter_mm": relief_d,
            "kind": "cylinder_cut",
            "sections": sections,
        })
    })
}

/// Checks a bolt's thread length against a blind hole's depth, warning when bottom clearance
/// is under 1 pitch (recommending 1-2 pitches of clearance).
fn blind_hole_bottoming_warning(bolt_len: f64, depth: f64, pitch: f64) -> Option<String> {
    let margin = depth - bolt_len;
    if margin < -1e-4 {
        let max_bolt = round((depth - pitch).max(0.0), 4);
        let min_depth = round(bolt_len + pitch, 4);
        Some(format!(
            "bolt thread length {} mm exceeds blind hole depth {} mm by {} mm: bolt will bottom out before seating; shorten length to <= {} mm or deepen hole to >= {} mm (leaving 1-2 pitches of clearance)",
            fmt(bolt_len), fmt(depth), fmt(-margin), fmt(max_bolt), fmt(min_depth)
        ))
    } else if margin < pitch - 1e-4 {
        Some(format!(
            "bolt thread length {} mm leaves only {} mm to the blind hole floor ({} mm, under 1 pitch = {} mm): bolt tip may collide with the unthreaded hole bottom; leave 1-2 pitches ({}..{} mm) of clearance",
            fmt(bolt_len), fmt(margin), fmt(depth), fmt(pitch), fmt(pitch), fmt(2.0 * pitch)
        ))
    } else {
        None
    }
}

/// The diameter: given, or read from the picked face.
fn diameter(p: &Params, model: &mut dyn Model, face_key: &str) -> R<f64> {
    if let Some(d) = p.f64("diameter") {
        return Ok(d);
    }
    let pick = p.picks.get(face_key).cloned().unwrap_or_default();
    let point = p.get(face_key).and_then(as_point).unwrap_or([0.0; 3]);
    match (pick.body, pick.index) {
        (Some(body), Some(index)) => model.face_diameter(&body, index, point).ok_or_else(|| {
            InputError::new(
                "diameter",
                format!("could not read the diameter of face {index} of {body}; give diameter"),
            )
        }),
        _ => Err(InputError::new(
            "diameter",
            "required when the face is a point rather than a pick",
        )),
    }
}

/// Resolves `thread_axis`: uses the caller's explicit value when provided, otherwise reads
/// the picked face's cylinder axis from the model (falling back to `"Z"`).
fn resolve_thread_axis(p: &Params, model: &mut dyn Model, face_key: &str) -> Value {
    if p.explicit.contains("thread_axis") {
        return p.get("thread_axis").cloned().unwrap_or(json!("Z"));
    }
    if let Some(pick) = p.picks.get(face_key) {
        if let (Some(body), Some(index)) = (&pick.body, pick.index) {
            let point = p.get(face_key).and_then(as_point).unwrap_or([0.0; 3]);
            if let Some(ax) = model.face_axis(body, index, point) {
                return json!(ax);
            }
        }
    }
    p.get("thread_axis").cloned().unwrap_or(json!("Z"))
}

fn plan_printed_thread(ctx: &mut Ctx, p: &Params, model: &mut dyn Model) -> R<Value> {
    let d = diameter(p, model, "face")?;
    let mut t = ThreadIn::from(p, d);
    t.thread_axis = resolve_thread_axis(p, model, "face");
    let external = p.str_or("kind", "external") == "external";
    let name = p.get("name").and_then(Value::as_str).map(String::from);
    let mut res = printed_thread(ctx, p.v["face"].clone(), external, &t, name, &p.v)?;
    let relief_on = p.get("relief").and_then(Value::as_bool).unwrap_or(false);
    if !external && relief_on && (p.get("length").is_some() || p.get("offset").is_some()) {
        let r = resolve(ctx.s, &t);
        let body = p.picks.get("face").and_then(|pk| pk.body.clone());
        let cyl = pick_cylinder(p, model, "face");
        let feat_base = res["feature"].as_str().unwrap_or("thread").to_string();
        match (cyl, body) {
            (Some(c_face), Some(b)) => {
                if let Some(rel) = emit_bore_relief(
                    ctx,
                    c_face,
                    &b,
                    d,
                    r.c,
                    p.get("from").and_then(as_point),
                    p.f64("offset"),
                    p.f64("length"),
                    &feat_base,
                ) {
                    res["relief"] = rel;
                }
            }
            _ => {
                if let Some(Value::Array(w)) = res.get_mut("warnings") {
                    w.push(json!(
                        "relief skipped: pick a face with body and index so the bore length can be read"
                    ));
                }
            }
        }
    }
    Ok(res)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PhaseTarget {
    None,
    Bolt,
    Nut,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PhaseAlignment {
    target: PhaseTarget,
    from: [f64; 3],
    offset_mm: f64,
    /// True when the offset creates an unthreaded strip inside the mating part's axial span.
    overlaps_unthreaded: bool,
}

fn norm3(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = dot3(v, v).sqrt();
    (n > 1e-12).then_some([v[0] / n, v[1] / n, v[2] / n])
}

/// Canonicalizes a unit axis to match SolidCraft's helix start direction (positive along the
/// dominant component, breaking ties Z > Y > X).
fn canonical_axis(a: [f64; 3]) -> [f64; 3] {
    let (ax, ay, az) = (a[0].abs(), a[1].abs(), a[2].abs());
    let sign = if az >= ay && az >= ax {
        a[2]
    } else if ay >= ax {
        a[1]
    } else {
        a[0]
    };
    if sign < 0.0 {
        [-a[0], -a[1], -a[2]]
    } else {
        a
    }
}

/// Computes the `from` + `offset` shift that places a coaxial bolt's crests centred in its
/// nut's grooves (`(s_nut - s_bolt) ≡ pitch/2 (mod pitch)`). Returns `None` when the faces are
/// not coaxial or cylinder extents cannot be determined.
fn compute_phase_alignment(
    bolt: CylinderFace,
    nut: CylinderFace,
    pitch: f64,
) -> Option<PhaseAlignment> {
    if pitch <= 0.0 || bolt.radius <= 0.0 || nut.radius <= 0.0 || bolt.area <= 0.0 || nut.area <= 0.0
    {
        return None;
    }
    let ab = norm3(bolt.axis)?;
    let an = norm3(nut.axis)?;
    if dot3(ab, an).abs() < 0.999 {
        return None;
    }
    let u = canonical_axis(ab);
    let diff = [
        nut.centroid[0] - bolt.centroid[0],
        nut.centroid[1] - bolt.centroid[1],
        nut.centroid[2] - bolt.centroid[2],
    ];
    let along = dot3(diff, u);
    let perp = [
        diff[0] - along * u[0],
        diff[1] - along * u[1],
        diff[2] - along * u[2],
    ];
    // Require coaxial axes (within 0.5 mm radial tolerance); parts modelled apart skip phase shift.
    if dot3(perp, perp).sqrt() > 0.5 {
        return None;
    }

    let h_b = bolt.area / (2.0 * std::f64::consts::PI * bolt.radius);
    let h_n = nut.area / (2.0 * std::f64::consts::PI * nut.radius);
    let s_b_min = dot3(bolt.centroid, u) - h_b / 2.0;
    let s_n_min = dot3(nut.centroid, u) - h_n / 2.0;
    let p_b_min = [
        round(bolt.centroid[0] - (h_b / 2.0) * u[0], 4),
        round(bolt.centroid[1] - (h_b / 2.0) * u[1], 4),
        round(bolt.centroid[2] - (h_b / 2.0) * u[2], 4),
    ];
    let p_n_min = [
        round(nut.centroid[0] - (h_n / 2.0) * u[0], 4),
        round(nut.centroid[1] - (h_n / 2.0) * u[1], 4),
        round(nut.centroid[2] - (h_n / 2.0) * u[2], 4),
    ];

    let wrap = |x: f64| -> f64 {
        let r = x.rem_euclid(pitch);
        if r < 1e-4 || (pitch - r) < 1e-4 {
            0.0
        } else {
            round(r, 4)
        }
    };
    let delta_n = wrap(s_b_min - s_n_min + pitch / 2.0);
    let delta_b = wrap(s_n_min - s_b_min - pitch / 2.0);

    if delta_n == 0.0 {
        return Some(PhaseAlignment {
            target: PhaseTarget::None,
            from: p_n_min,
            offset_mm: 0.0,
            overlaps_unthreaded: false,
        });
    }
    // Prefer shifting whichever part extends past the other at the start end so the unthreaded
    // offset strip sits outside the mating part (and prefer nut first to keep the bolt's tip chamfer).
    if s_n_min + delta_n <= s_b_min + 1e-4 {
        Some(PhaseAlignment {
            target: PhaseTarget::Nut,
            from: p_n_min,
            offset_mm: delta_n,
            overlaps_unthreaded: false,
        })
    } else if s_b_min + delta_b <= s_n_min + 1e-4 {
        Some(PhaseAlignment {
            target: PhaseTarget::Bolt,
            from: p_b_min,
            offset_mm: delta_b,
            overlaps_unthreaded: false,
        })
    } else {
        Some(PhaseAlignment {
            target: PhaseTarget::Nut,
            from: p_n_min,
            offset_mm: delta_n,
            overlaps_unthreaded: true,
        })
    }
}

fn plan_thread_pair(ctx: &mut Ctx, p: &Params, model: &mut dyn Model) -> R<Value> {
    let has_nut = p.get("nut_face").is_some();
    let has_hole = p.get("hole_position").is_some();
    if has_nut == has_hole {
        return Err(InputError::new(
            "nut_face",
            "give exactly one of nut_face or hole_position (+ depth)",
        ));
    }
    if has_hole && p.get("depth").is_none() {
        return Err(InputError::new("depth", "required with hole_position"));
    }
    let d = diameter(p, model, "bolt_face")?;
    let mut t = ThreadIn::from(p, d);
    t.thread_axis = resolve_thread_axis(p, model, "bolt_face");
    let r = resolve(ctx.s, &t);
    let pitch = r.pitch;
    let fit_label = match t.clearance_mm {
        Some(c) => format!("c{}", fmt(c)),
        None => t.fit.clone(),
    };
    let base = p
        .get("name")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| format!("M{}x{} {}", fmt(d), fmt(pitch), fit_label));
    let mut bolt_opt = Map::new();
    let mut nut_opt = Map::new();
    if let Some(l) = p.get("length") {
        bolt_opt.insert("length".into(), l.clone());
        nut_opt.insert("length".into(), l.clone());
    }
    if let Some(fr) = p.get("from") {
        if has_nut {
            nut_opt.insert("from".into(), fr.clone());
        } else {
            bolt_opt.insert("from".into(), fr.clone());
        }
    }
    let align_on = p.get("align_phase").and_then(Value::as_bool).unwrap_or(true)
        && p.get("from").is_none();
    let phase = if has_nut && align_on {
        match (
            pick_cylinder(p, model, "bolt_face"),
            pick_cylinder(p, model, "nut_face"),
        ) {
            (Some(bc), Some(nc)) => compute_phase_alignment(bc, nc, pitch),
            _ => None,
        }
    } else {
        None
    };
    if let Some(al) = phase {
        match al.target {
            PhaseTarget::Bolt => {
                bolt_opt.insert("from".into(), json!(al.from));
                bolt_opt.insert("offset".into(), json!(al.offset_mm));
                // SolidCraft refuses `tip: "start"` when `offset > 0` because the thread starts
                // inside the face rather than at the free end.
                bolt_opt.insert("tip".into(), json!("none"));
            }
            PhaseTarget::Nut => {
                nut_opt.insert("from".into(), json!(al.from));
                nut_opt.insert("offset".into(), json!(al.offset_mm));
            }
            PhaseTarget::None => {}
        }
    }
    let body = |key: &str, pick: &str| -> Option<String> {
        p.get(key)
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| p.picks.get(pick).and_then(|r| r.body.clone()))
    };
    let relief_on = p.get("relief").and_then(Value::as_bool).unwrap_or(false);
    let mut extra_warnings = Vec::new();
    let mut relief_info: Option<Value> = None;

    let bolt = printed_thread(
        ctx,
        p.v["bolt_face"].clone(),
        true,
        &t,
        Some(format!("{base} bolt")),
        &bolt_opt,
    )?;
    let nut = if has_nut {
        let mut nut = printed_thread(
            ctx,
            p.v["nut_face"].clone(),
            false,
            &t,
            Some(format!("{base} nut")),
            &nut_opt,
        )?;
        if let Some(Value::Array(w)) = nut.get_mut("warnings") {
            w.retain(|x| {
                !x.as_str()
                    .unwrap_or("")
                    .starts_with("internal thread: set to_bottom")
            });
        }
        if relief_on && p.get("length").is_some() {
            match (pick_cylinder(p, model, "nut_face"), body("nut_body", "nut_face")) {
                (Some(nc), Some(nb)) => {
                    relief_info = emit_bore_relief(
                        ctx,
                        nc,
                        &nb,
                        d,
                        r.c,
                        p.get("from").and_then(as_point),
                        None,
                        p.f64("length"),
                        &base,
                    );
                }
                _ => {
                    extra_warnings.push(
                        "relief skipped: give a nut_face pick with body and index so the bore length can be read".into(),
                    );
                }
            }
        }
        nut
    } else {
        let depth_num = p.f64("depth");
        let len_num = p.f64("length");
        // Check blind-hole bottoming: use explicit length or the bolt cylinder's full length.
        let bolt_len = len_num.or_else(|| {
            pick_cylinder(p, model, "bolt_face")
                .filter(|c| c.radius > 0.0 && c.area > 0.0)
                .map(|c| c.area / (2.0 * std::f64::consts::PI * c.radius))
        });
        if let (Some(bl), Some(dep)) = (bolt_len, depth_num) {
            if let Some(w) = blind_hole_bottoming_warning(bl, dep, pitch) {
                extra_warnings.push(w);
            }
        }
        let (thread_depth, relief_cb) = match (len_num, depth_num) {
            (Some(len), Some(dep)) if len < dep - 1e-4 => {
                if relief_on {
                    let cb = round(dep - len, 4);
                    relief_info = Some(json!({
                        "diameter_mm": round(d + 2.0 * r.c, 4),
                        "depth_mm": cb,
                        "kind": "counterbore",
                    }));
                    (None, Some(cb))
                } else {
                    (p.get("length").cloned(), None)
                }
            }
            _ => (None, None),
        };
        tapped_hole(
            ctx,
            p.v["hole_position"].clone(),
            p.get("depth").cloned(),
            thread_depth,
            relief_cb,
            &t,
            &format!("{base} tapped hole"),
        )?
    };
    let check = ctx.name(&format!("{base} clearance check"));
    let nut_pick = if has_nut { "nut_face" } else { "hole_position" };
    let mut warnings = Vec::new();
    let check_on = p.get("check").and_then(Value::as_bool).unwrap_or(true);
    match (body("bolt_body", "bolt_face"), body("nut_body", nut_pick)) {
        _ if !check_on => {}
        (Some(b), Some(n)) if b != n => ctx.cmd("inspect.clearance", json!({"bodies": [b, n]})),
        (Some(_), Some(_)) => {
            warnings.push("bolt and nut are the same body: no clearance check emitted".to_string())
        }
        _ => warnings.push(
            "no clearance check emitted: give bolt_body and nut_body (body names)".to_string(),
        ),
    }
    warnings.extend(extra_warnings);
    let gap = round(
        nut["pitch_d"].as_f64().unwrap_or(0.0) - bolt["pitch_d"].as_f64().unwrap_or(0.0),
        4,
    );
    match phase {
        Some(al) if al.overlaps_unthreaded => {
            warnings.push(format!(
                "phase aligned with {} mm offset on the nut, leaving its first {} mm unthreaded at the start face (may still overlap the bolt there unless one part extends at least {} mm past the other)",
                fmt(al.offset_mm), fmt(al.offset_mm), fmt(al.offset_mm)
            ));
        }
        Some(_) => {}
        None => {
            warnings.push("the two helices must be in phase (seat the nut with solid.thread from+offset); inspect.clearance \
                           reports overlap otherwise, and may abort ('intersection loop is left open') when they are in phase".into());
        }
    }
    if gap <= 0.0 {
        warnings.push("no diametral gap between bolt and nut: they will interfere".into());
    }
    let mut res = json!({
        "bolt": bolt, "nut": nut, "diametral_gap_mm": gap, "radial_gap_mm": round(gap / 2.0, 4),
        "clearance_check": check, "expect": "inspect.clearance reports no overlap", "warnings": warnings,
    });
    if let Some(al) = phase {
        let part = match al.target {
            PhaseTarget::Bolt => "bolt",
            PhaseTarget::Nut => "nut",
            PhaseTarget::None => "none",
        };
        res["phase_shift_mm"] = json!(al.offset_mm);
        res["phase_aligned_part"] = json!(part);
    }
    if let Some(rel) = relief_info {
        res["relief"] = rel;
    }
    Ok(res)
}

fn plan_thread_coupon(ctx: &mut Ctx, p: &Params) -> R<Value> {
    let d = p.f64("diameter").unwrap_or(12.0);
    let len = p.f64("length").unwrap_or(12.0);
    let nh = p.f64("nut_height").unwrap_or(8.0);
    let wall = p.f64("wall").unwrap_or(4.0);
    let gap = p.f64("gap").unwrap_or(6.0);
    let cl: Vec<f64> = match p.get("clearances").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(Value::as_f64).collect(),
        None => {
            let start = p.f64("clearance_start").unwrap_or(0.05);
            let step = p.f64("clearance_step").unwrap_or(0.05);
            let n = p.get("count").and_then(Value::as_i64).unwrap_or(7);
            (0..n).map(|i| round(start + step * i as f64, 4)).collect()
        }
    };
    if cl.iter().any(|c| *c > 2.0) {
        return Err(InputError::new(
            "count",
            "the last clearance would be over 2 mm; use fewer pairs or a smaller step",
        ));
    }
    let o = p.get("origin").and_then(as_point).unwrap_or([0.0; 3]);
    let (ox, oy, oz) = (o[0], o[1], o[2]);
    let outer_r = d / 2.0 + wall;
    let head_h = 4.0;
    let step = 2.0 * outer_r + gap;
    let row = 2.0 * outer_r + gap;
    let hand = p.str_or("hand", "right").to_string();
    let print_axis = p.get("print_axis").cloned().unwrap_or(json!("Z"));
    let mut pairs = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for (i, &c) in cl.iter().enumerate() {
        let x = ox + i as f64 * step;
        let tag = format!("coupon c{}", fmt(c));
        let body = ctx.name(&format!("{tag} bolt"));
        let head = ctx.name(&format!("{tag} bolt head"));
        ctx.cmd(
            "solid.cylinder",
            json!({"base": [x, oy, oz], "axis": "Z", "diameter": 2.0 * outer_r,
            "height": head_h, "operation": "new", "body_name": body, "name": head}),
        );
        let shaft = ctx.name(&format!("{tag} bolt shaft"));
        ctx.cmd(
            "solid.cylinder",
            json!({"base": [x, oy, oz + head_h], "axis": "Z", "diameter": d,
            "height": len, "operation": "join", "name": shaft}),
        );
        let t = ThreadIn {
            d,
            pitch: Some(p.f64("pitch").unwrap_or(ctx.s.pitch)),
            angle: Some(p.f64("angle").unwrap_or(ctx.s.angle)),
            fit: "snug".into(),
            clearance_mm: Some(c),
            hand: hand.clone(),
            starts: 1,
            print_axis: print_axis.clone(),
            thread_axis: json!("Z"),
        };
        let mut opt = Map::new();
        opt.insert("from".into(), json!([x, oy, oz + head_h + len])); // the free end; the head end is not free
        let mut bolt = printed_thread(
            ctx,
            json!([x + d / 2.0, oy, oz + head_h + len / 2.0]),
            true,
            &t,
            Some(format!("{tag} bolt thread")),
            &opt,
        )?;
        let ny = oy + row;
        let nut_body = ctx.name(&format!("{tag} nut"));
        let blank = ctx.name(&format!("{tag} nut blank"));
        ctx.cmd(
            "solid.cylinder",
            json!({"base": [x, ny, oz], "axis": "Z", "diameter": 2.0 * outer_r,
            "height": nh, "operation": "new", "body_name": nut_body, "name": blank}),
        );
        let mut nut = tapped_hole(
            ctx,
            json!([x, ny, oz + nh]),
            None,
            None,
            None,
            &t,
            &format!("{tag} nut thread"),
        )?;
        for r in [&mut bolt, &mut nut] {
            if let Some(Value::Array(ws)) = r.as_object_mut().and_then(|m| m.remove("warnings")) {
                for w in ws.into_iter().filter_map(|w| w.as_str().map(String::from)) {
                    if !warnings.contains(&w) {
                        warnings.push(w);
                    }
                }
            }
        }
        pairs.push(json!({"clearance_mm": c, "bolt": bolt, "nut": nut}));
    }
    let w = (cl.len() as f64 - 1.0) * step + 2.0 * outer_r;
    let h = row + 2.0 * outer_r;
    if w.max(h) > 220.0 {
        warnings.push(format!(
            "footprint {} x {} mm may not fit the bed; use fewer clearances",
            fmt(w),
            fmt(h)
        ));
    }
    Ok(json!({
        "pairs": pairs, "footprint_mm": [round(w, 2), round(h, 2)],
        "how_to_use": "Print, then find the tightest pair that turns by hand. Use its clearance for 'snug', \
                       one step tighter for 'press', two steps looser for 'free'.",
        "warnings": warnings,
    }))
}

/// Resolves a string geometry ref (`"Body/FaceName"`), `{"geometry-ref": "Body/FaceName"}`,
/// or `{"body": "Body", "name": "FaceName"}` (without `point`) into a full pick object.
fn expand_face_ref(field: &str, v: &Value, model: &mut dyn Model) -> R<Option<Value>> {
    fn split_ref(s: &str) -> Option<(&str, &str)> {
        let (b, f) = s.split_once('/')?;
        (!b.is_empty() && !f.is_empty()).then_some((b, f))
    }
    let item = match v {
        Value::Array(a) if a.len() == 1 => &a[0],
        other => other,
    };
    let (body, face_name) = if let Some(s) = item.as_str() {
        let Some(pair) = split_ref(s) else {
            return Ok(None);
        };
        pair
    } else if let Some(obj) = item.as_object() {
        if obj.contains_key("point") || obj.contains_key("face") {
            return Ok(None);
        }
        if let Some(gref) = obj.get("geometry-ref").and_then(Value::as_str) {
            let Some(pair) = split_ref(gref) else {
                return Err(InputError::new(
                    field,
                    format!("expected geometry-ref \"Body/FaceName\", got {gref:?}"),
                ));
            };
            pair
        } else if let (Some(b), Some(n)) = (
            obj.get("body").and_then(Value::as_str),
            obj.get("name").and_then(Value::as_str),
        ) {
            (b, n)
        } else {
            return Ok(None);
        }
    } else {
        return Ok(None);
    };
    let (index, point) = model.resolve_face_ref(body, face_name).ok_or_else(|| {
        InputError::new(
            field,
            format!("could not resolve face {face_name:?} on body {body:?}"),
        )
    })?;
    Ok(Some(json!([{
        "type": "face",
        "body": body,
        "index": index,
        "point": point,
    }])))
}

/// Fills omitted face picks from `selection.get` when `use_selection: true`, and expands any
/// `"Body/FaceName"` or `{"geometry-ref": ...}` face references before validation.
fn resolve_model_picks(entry: &str, params: &Value, model: &mut dyn Model) -> R<Value> {
    let Some(obj) = params.as_object() else {
        return Ok(params.clone());
    };
    let mut out = obj.clone();
    let use_sel = out
        .get("use_selection")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_empty_pick = |m: &Map<String, Value>, k: &str| match m.get(k) {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) if a.is_empty() => true,
        _ => false,
    };
    if use_sel {
        match entry {
            "printed_thread" if is_empty_pick(&out, "face") => {
                let faces = model.selected_faces();
                let first = faces.into_iter().next().ok_or_else(|| {
                    InputError::new(
                        "face",
                        "use_selection is true, but no face is currently selected",
                    )
                })?;
                out.insert("face".into(), json!([first]));
            }
            "thread_pair" => {
                let need_bolt = is_empty_pick(&out, "bolt_face");
                let need_nut =
                    is_empty_pick(&out, "nut_face") && is_empty_pick(&out, "hole_position");
                if need_bolt || need_nut {
                    let faces = model.selected_faces();
                    let mut iter = faces.into_iter();
                    if need_bolt {
                        let first = iter.next().ok_or_else(|| {
                            InputError::new(
                                "bolt_face",
                                "use_selection is true, but no face is currently selected",
                            )
                        })?;
                        out.insert("bolt_face".into(), json!([first]));
                    }
                    if need_nut {
                        if let Some(second) = iter.next() {
                            out.insert("nut_face".into(), json!([second]));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let pick_fields: &[&str] = match entry {
        "printed_thread" => &["face"],
        "thread_pair" => &["bolt_face", "nut_face", "hole_position"],
        _ => &[],
    };
    for &field in pick_fields {
        if let Some(v) = out.get(field) {
            if let Some(expanded) = expand_face_ref(field, v, model)? {
                out.insert(field.into(), expanded);
            }
        }
    }
    Ok(Value::Object(out))
}

fn plan_into(ctx: &mut Ctx, entry: &str, params: &Value, model: &mut dyn Model) -> R<Value> {
    let resolved = resolve_model_picks(entry, params, model)?;
    let p = validate(entry, &resolved)?;
    match entry {
        "printed_thread" => plan_printed_thread(ctx, &p, model),
        "thread_pair" => plan_thread_pair(ctx, &p, model),
        "thread_coupon" => plan_thread_coupon(ctx, &p),
        _ => Err(InputError::new(
            "entry",
            format!("'{entry}' is not a modelling entry"),
        )),
    }
}

/// Plan an edit entry: validate, read the model where needed, list the commands.
pub fn plan(entry: &str, params: &Value, s: &Settings, model: &mut dyn Model) -> R<Plan> {
    let mut ctx = Ctx {
        s,
        commands: Vec::new(),
        names: HashSet::new(),
    };
    let result = plan_into(&mut ctx, entry, params, model)?;
    Ok(Plan {
        commands: ctx.commands,
        result,
    })
}

/// Plan several entries as one batch (one undo step). `items` is `[{"entry", "params"}, ...]`;
/// feature names stay unique across them, and the result is the list of each entry's result.
/// An error's field is prefixed with the item, as in `items[1].kind`.
pub fn plan_many(items: &Value, s: &Settings, model: &mut dyn Model) -> R<Plan> {
    let list = items
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| InputError::new("items", "expected a non-empty list of {entry, params}"))?;
    let mut ctx = Ctx {
        s,
        commands: Vec::new(),
        names: HashSet::new(),
    };
    let mut results = Vec::new();
    for (i, it) in list.iter().enumerate() {
        let entry = it.get("entry").and_then(Value::as_str).ok_or_else(|| {
            InputError::new(
                format!("items[{i}]"),
                "expected {\"entry\": ..., \"params\": {...}}",
            )
        })?;
        let params = it.get("params").cloned().unwrap_or_else(|| json!({}));
        let r = plan_into(&mut ctx, entry, &params, model).map_err(|e| InputError {
            field: format!("items[{i}].{}", e.field),
            reason: e.reason,
        })?;
        results.push(r);
    }
    Ok(Plan {
        commands: ctx.commands,
        result: Value::Array(results),
    })
}

/// `thread_settings`: read or update the fit table. Returns the reply and whether to save.
pub fn settings_entry(params: &Value, s: &mut Settings) -> R<(Value, bool)> {
    let p = validate("thread_settings", params)?;
    let mut updated: Vec<&str> = Vec::new();
    if p.str_or("action", "read") == "update" {
        for fit in FITS {
            if let Some(v) = p.f64(fit) {
                s.set_clearance(fit, v);
                updated.push(fit);
            }
        }
        for (k, slot) in [
            ("angle", &mut s.angle),
            ("pitch", &mut s.pitch),
            ("nozzle", &mut s.nozzle),
            ("layer", &mut s.layer),
        ] {
            if let Some(v) = p.f64(k) {
                *slot = v;
                updated.push(k);
            }
        }
        if updated.is_empty() {
            return Err(InputError::new(
                "action",
                "update needs at least one value to change",
            ));
        }
    } else if THREAD_SETTINGS
        .iter()
        .any(|f| f.name != "action" && p.get(f.name).is_some())
    {
        return Err(InputError::new(
            "action",
            "values given but action is 'read'; use action='update'",
        ));
    }
    let mut reply = s.to_json();
    reply["updated"] = json!(updated);
    reply["stored"] = json!("user settings (follow you between designs)");
    reply["warnings"] = json!([]);
    Ok((reply, !updated.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_trims_zeros() {
        assert_eq!(fmt(19.8), "19.8");
        assert_eq!(fmt(20.0), "20");
        assert_eq!(fmt(0.05), "0.05");
        assert_eq!(fmt(-0.00001), "0");
        assert_eq!(fmt(100.0), "100");
    }

    #[test]
    fn drill_rounds_to_the_nearest_thousandth() {
        // Both checked against SolidCraft: the first rounds up, the second down.
        assert_eq!(drill_diameter(profile(12.05, 1.75, 80.0).minor_d), 10.747);
        assert_eq!(drill_diameter(profile(12.05, 3.0, 80.0).minor_d), 9.815);
    }

    #[test]
    fn tapped_hole_refuses_several_starts() {
        let base = json!({"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 15, "diameter": 20});
        let mut two = base.clone();
        two["starts"] = json!(2);
        let e = plan("thread_pair", &two, &Settings::default(), &mut NoModel)
            .err()
            .unwrap();
        assert_eq!(e.field, "starts");
        let mut left = base;
        left["hand"] = json!("left");
        let p = plan("thread_pair", &left, &Settings::default(), &mut NoModel).unwrap();
        let hole = p
            .commands
            .iter()
            .find(|c| c["command"] == "solid.hole")
            .unwrap();
        assert_eq!(hole["params"]["hand"], "left");
        assert!(hole["params"].get("starts").is_none());
    }

    #[test]
    fn pick_supplies_body_and_point() {
        let p = validate("printed_thread", &json!({
            "face": [{"type": "face", "body": "Shaft", "index": 3, "point": [10, 0, 5]}], "kind": "external", "diameter": 20
        })).unwrap();
        assert_eq!(p.v["face"], json!([10.0, 0.0, 5.0]));
        assert_eq!(p.picks["face"].body.as_deref(), Some("Shaft"));
    }

    #[test]
    fn wrong_pick_kind_names_field() {
        let e = validate("printed_thread", &json!({
            "face": [{"type": "edge", "body": "B", "index": 1, "point": [0, 0, 0]}], "kind": "external", "diameter": 20
        })).err().unwrap();
        assert_eq!(e.field, "face");
    }

    struct Fixed(f64);
    impl Model for Fixed {
        fn face_diameter(&mut self, _: &str, _: i64, _: [f64; 3]) -> Option<f64> {
            Some(self.0)
        }
    }

    #[test]
    fn diameter_from_pick_and_bodies_from_picks() {
        let pick =
            |b: &str, x: f64| json!([{"type": "face", "body": b, "index": 0, "point": [x, 0, 5]}]);
        let plan = plan(
            "thread_pair",
            &json!({"bolt_face": pick("Bolt", 10.0), "nut_face": pick("Nut", 40.0)}),
            &Settings::default(),
            &mut Fixed(20.0),
        )
        .unwrap();
        let ids: Vec<&str> = plan
            .commands
            .iter()
            .map(|c| c["command"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["solid.thread", "solid.thread", "inspect.clearance"]);
        assert_eq!(plan.commands[2]["params"]["bodies"], json!(["Bolt", "Nut"]));
        assert_eq!(
            plan.commands[0]["params"]["designation"],
            "Custom 19.8x3x80"
        );
    }

    #[test]
    fn point_without_diameter_is_an_error() {
        let e = plan(
            "printed_thread",
            &json!({"face": [0, 0, 0], "kind": "external"}),
            &Settings::default(),
            &mut NoModel,
        )
        .err()
        .unwrap();
        assert_eq!(e.field, "diameter");
    }

    #[test]
    fn coupon_from_start_step_count() {
        let plan = plan(
            "thread_coupon",
            &json!({"clearance_start": 0.1, "clearance_step": 0.1, "count": 3}),
            &Settings::default(),
            &mut NoModel,
        )
        .unwrap();
        let cl: Vec<f64> = plan.result["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["clearance_mm"].as_f64().unwrap())
            .collect();
        assert_eq!(cl, [0.1, 0.2, 0.3]);
        assert!(plan.commands.len() == 15);
    }

    #[test]
    fn settings_update_and_read() {
        let mut s = Settings::default();
        let (r, save) = settings_entry(&json!({"action": "update", "snug": 0.18}), &mut s).unwrap();
        assert!(save);
        assert_eq!(r["clearance"]["snug"], json!(0.18));
        let (_, save) = settings_entry(&json!({}), &mut s).unwrap();
        assert!(!save);
        assert_eq!(
            settings_entry(&json!({"snug": 0.1}), &mut s)
                .err()
                .unwrap()
                .field,
            "action"
        );
        assert_eq!(Settings::from_json(&s.to_json()), s);
    }

    #[test]
    fn missing_pick_reports_received_keys_and_envelope_hint() {
        let e = validate("printed_thread", &json!({})).err().unwrap();
        assert_eq!(e.field, "face");
        assert!(
            e.reason.contains("received no keys") && e.reason.contains("\"params\""),
            "unexpected reason: {}",
            e.reason
        );
        let e = validate("thread_pair", &json!({"diameter": 16, "pitch": 3}))
            .err()
            .unwrap();
        assert_eq!(e.field, "bolt_face");
        assert_eq!(e.reason, "required (received: diameter, pitch)");
    }

    #[test]
    fn pick_accepts_selection_get_and_alt_shapes() {
        // selection.get item with `kind` instead of `type`
        let p = validate("printed_thread", &json!({
            "face": [{"kind": "face", "body": "Shaft", "index": 0, "point": [10, 0, 5]}],
            "kind": "external",
            "diameter": 20
        }))
        .unwrap();
        assert_eq!(p.picks["face"].body.as_deref(), Some("Shaft"));
        assert_eq!(p.picks["face"].index, Some(0));

        // object without type/kind, and `face: [x, y, z]`
        let p2 = validate("printed_thread", &json!({
            "face": {"body": "Shaft", "face": [10, 0, 5]},
            "kind": "external",
            "diameter": 20
        }))
        .unwrap();
        assert_eq!(p2.v["face"], json!([10.0, 0.0, 5.0]));
        assert_eq!(p2.picks["face"].body.as_deref(), Some("Shaft"));
    }

    struct StubSelection {
        diameter: f64,
        selected: Vec<Value>,
    }
    impl Model for StubSelection {
        fn face_diameter(&mut self, _: &str, _: i64, _: [f64; 3]) -> Option<f64> {
            Some(self.diameter)
        }
        fn resolve_face_ref(&mut self, body: &str, face_name: &str) -> Option<(i64, [f64; 3])> {
            (body == "Shaft" && face_name == "F1:side").then_some((0, [10.0, 0.0, 10.0]))
        }
        fn selected_faces(&mut self) -> Vec<Value> {
            self.selected.clone()
        }
    }

    #[test]
    fn face_ref_and_use_selection_resolve_picks() {
        let mut model = StubSelection {
            diameter: 20.0,
            selected: vec![
                json!({"type": "face", "kind": "face", "body": "Bolt", "index": 0, "point": [10, 0, 10]}),
                json!({"type": "face", "kind": "face", "body": "Nut", "index": 3, "point": [50, 0, 5]}),
            ],
        };
        let p1 = plan(
            "printed_thread",
            &json!({"face": "Shaft/F1:side", "kind": "external"}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert_eq!(p1.result["major_d"], 19.8);

        let p2 = plan(
            "printed_thread",
            &json!({"face": {"geometry-ref": "Shaft/F1:side"}, "kind": "external"}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert_eq!(p2.result["major_d"], 19.8);

        let p3 = plan(
            "thread_pair",
            &json!({"use_selection": true}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert_eq!(p3.commands[2]["params"]["bodies"], json!(["Bolt", "Nut"]));

        let mut empty = StubSelection {
            diameter: 20.0,
            selected: vec![],
        };
        let err = plan(
            "printed_thread",
            &json!({"use_selection": true, "kind": "external"}),
            &Settings::default(),
            &mut empty,
        )
        .err()
        .unwrap();
        assert_eq!(err.field, "face");
        assert!(err.reason.contains("no face is currently selected"));
    }

    struct Tilted(f64, [f64; 3]);
    impl Model for Tilted {
        fn face_diameter(&mut self, _: &str, _: i64, _: [f64; 3]) -> Option<f64> {
            Some(self.0)
        }
        fn face_axis(&mut self, _: &str, _: i64, _: [f64; 3]) -> Option<[f64; 3]> {
            Some(self.1)
        }
    }

    #[test]
    fn thread_axis_defaults_from_pick_and_explicit_overrides() {
        let tilt = 20f64.to_radians();
        let ax = [0.0, tilt.sin(), tilt.cos()];
        let pick = json!([{"type": "face", "body": "Spindle", "index": 0, "point": [10, 0, 5]}]);

        // Omitting thread_axis uses the picked cylinder axis -> 90 - |40 - 20| = 70 deg (poor).
        let p = plan(
            "printed_thread",
            &json!({"face": pick, "kind": "external"}),
            &Settings::default(),
            &mut Tilted(20.0, ax),
        )
        .unwrap();
        assert_eq!(p.result["overhang_deg"], 70.0);
        assert!(p.result["warnings"].to_string().contains("poor"));

        // Explicit thread_axis overrides the picked cylinder axis.
        let p_override = plan(
            "printed_thread",
            &json!({"face": pick, "kind": "external", "thread_axis": "Z"}),
            &Settings::default(),
            &mut Tilted(20.0, ax),
        )
        .unwrap();
        assert_eq!(p_override.result["overhang_deg"], 50.0);

        // Explicit vector print_axis works too (aligned with the tilted cylinder -> 50 deg).
        let p_vec = plan(
            "printed_thread",
            &json!({"face": pick, "kind": "external", "print_axis": [0.0, tilt.sin(), tilt.cos()]}),
            &Settings::default(),
            &mut Tilted(20.0, ax),
        )
        .unwrap();
        assert_eq!(p_vec.result["overhang_deg"], 50.0);

        // thread_pair defaults thread_axis from bolt_face pick.
        let nut_pick = json!([{"type": "face", "body": "Nut", "index": 3, "point": [50, 0, 5]}]);
        let pair = plan(
            "thread_pair",
            &json!({"bolt_face": pick, "nut_face": nut_pick}),
            &Settings::default(),
            &mut Tilted(20.0, ax),
        )
        .unwrap();
        assert_eq!(pair.result["bolt"]["overhang_deg"], 70.0);
        assert_eq!(pair.result["nut"]["overhang_deg"], 70.0);
    }

    #[test]
    fn plan_only_validates_on_modelling_entries() {
        let p = plan(
            "printed_thread",
            &json!({"face": [10, 0, 5], "kind": "external", "diameter": 20, "plan_only": true}),
            &Settings::default(),
            &mut NoModel,
        )
        .unwrap();
        assert_eq!(p.commands.len(), 1);
        assert_eq!(p.commands[0]["command"], "solid.thread");
        let err = validate(
            "printed_thread",
            &json!({"face": [10, 0, 5], "kind": "external", "diameter": 20, "plan_only": "yes"}),
        )
        .err()
        .unwrap();
        assert_eq!(err.field, "plan_only");
    }

    struct CylModel(HashMap<(String, i64), CylinderFace>);
    impl Model for CylModel {
        fn face_diameter(&mut self, body: &str, index: i64, point: [f64; 3]) -> Option<f64> {
            self.face_cylinder(body, index, point).map(|c| 2.0 * c.radius)
        }
        fn face_cylinder(&mut self, body: &str, index: i64, _: [f64; 3]) -> Option<CylinderFace> {
            self.0.get(&(body.to_string(), index)).copied()
        }
    }

    fn z_cyl(x: f64, z0: f64, h: f64, r: f64) -> CylinderFace {
        CylinderFace {
            origin: [x, 0.0, z0],
            axis: [0.0, 0.0, 1.0],
            radius: r,
            centroid: [x, 0.0, z0 + h / 2.0],
            area: 2.0 * std::f64::consts::PI * r * h,
        }
    }

    #[test]
    fn coaxial_pair_aligns_phase_automatically() {
        let mut map = HashMap::new();
        map.insert(("Bolt".into(), 0), z_cyl(0.0, 0.0, 20.0, 10.0));
        map.insert(("Nut".into(), 3), z_cyl(0.0, 5.0, 10.0, 10.0));
        let mut model = CylModel(map);
        let bolt_pick = json!([{"type": "face", "body": "Bolt", "index": 0, "point": [10, 0, 2]}]);
        let nut_pick = json!([{"type": "face", "body": "Nut", "index": 3, "point": [10, 0, 10]}]);

        let p = plan(
            "thread_pair",
            &json!({"bolt_face": bolt_pick, "nut_face": nut_pick}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert_eq!(p.result["phase_shift_mm"], 0.5);
        assert_eq!(p.result["phase_aligned_part"], "bolt");
        assert_eq!(p.commands[0]["params"]["offset"], 0.5);
        assert_eq!(p.commands[0]["params"]["from"], json!([0.0, 0.0, 0.0]));
        assert_eq!(p.commands[0]["params"]["tip"], "none");
        assert!(p.commands[1]["params"].get("offset").is_none());
        assert!(p.result["warnings"].as_array().unwrap().is_empty());

        // align_phase: false disables alignment.
        let p_off = plan(
            "thread_pair",
            &json!({"bolt_face": bolt_pick, "nut_face": nut_pick, "align_phase": false}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert!(p_off.result.get("phase_shift_mm").is_none());
        assert!(p_off.commands[0]["params"].get("offset").is_none());
    }

    #[test]
    fn coaxial_pair_prefers_shifting_nut_when_nut_extends_below_bolt() {
        let mut map = HashMap::new();
        map.insert(("Bolt".into(), 0), z_cyl(0.0, 5.0, 20.0, 10.0));
        map.insert(("Nut".into(), 3), z_cyl(0.0, 0.0, 15.0, 10.0));
        let mut model = CylModel(map);
        let bolt_pick = json!([{"type": "face", "body": "Bolt", "index": 0, "point": [10, 0, 20]}]);
        let nut_pick = json!([{"type": "face", "body": "Nut", "index": 3, "point": [10, 0, 2]}]);

        let p = plan(
            "thread_pair",
            &json!({"bolt_face": bolt_pick, "nut_face": nut_pick}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert_eq!(p.result["phase_shift_mm"], 0.5);
        assert_eq!(p.result["phase_aligned_part"], "nut");
        assert_eq!(p.commands[0]["params"]["tip"], "start");
        assert_eq!(p.commands[1]["params"]["offset"], 0.5);
        assert_eq!(p.commands[1]["params"]["from"], json!([0.0, 0.0, 0.0]));
    }

    #[test]
    fn non_coaxial_pair_skips_phase_alignment() {
        let mut map = HashMap::new();
        map.insert(("Bolt".into(), 0), z_cyl(0.0, 0.0, 20.0, 10.0));
        map.insert(("Nut".into(), 3), z_cyl(40.0, 0.0, 10.0, 10.0));
        let mut model = CylModel(map);
        let bolt_pick = json!([{"type": "face", "body": "Bolt", "index": 0, "point": [10, 0, 10]}]);
        let nut_pick = json!([{"type": "face", "body": "Nut", "index": 3, "point": [50, 0, 5]}]);

        let p = plan(
            "thread_pair",
            &json!({"bolt_face": bolt_pick, "nut_face": nut_pick}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert!(p.result.get("phase_shift_mm").is_none());
        assert!(p.commands[0]["params"].get("offset").is_none());
        assert!(p.commands[1]["params"].get("offset").is_none());
    }

    #[test]
    fn partial_bore_relief_cuts_untapped_sections() {
        let mut map = HashMap::new();
        map.insert(("Nut".into(), 3), z_cyl(0.0, 0.0, 20.0, 10.0));
        let mut model = CylModel(map);
        let pick = json!([{"type": "face", "body": "Nut", "index": 3, "point": [10, 0, 5]}]);

        let p = plan(
            "printed_thread",
            &json!({"face": pick, "kind": "internal", "from": [0, 0, 0], "offset": 2.0, "length": 10.0, "relief": true}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        let cuts: Vec<&Value> = p
            .commands
            .iter()
            .filter(|c| c["command"] == "solid.cylinder")
            .map(|c| &c["params"])
            .collect();
        assert_eq!(cuts.len(), 2);
        // Entry relief: z = 0..2, diameter = 20 + 2*0.2 = 20.4
        assert_eq!(cuts[0]["diameter"], 20.4);
        assert_eq!(cuts[0]["height"], 2.0);
        assert_eq!(cuts[0]["base"], json!([0.0, 0.0, 0.0]));
        assert_eq!(cuts[0]["targets"], json!(["Nut"]));
        // Far relief: z = 12..20, height = 8.0
        assert_eq!(cuts[1]["diameter"], 20.4);
        assert_eq!(cuts[1]["height"], 8.0);
        assert_eq!(cuts[1]["base"], json!([0.0, 0.0, 12.0]));
        assert_eq!(p.result["relief"]["diameter_mm"], 20.4);
    }

    #[test]
    fn pair_tapped_hole_relief_and_bottoming_warnings() {
        // 1. Bolt length equals blind hole depth -> warns under 1 pitch clearance.
        let p_eq = plan(
            "thread_pair",
            &json!({"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 15, "length": 15, "diameter": 20}),
            &Settings::default(),
            &mut NoModel,
        )
        .unwrap();
        assert!(p_eq.result["warnings"]
            .to_string()
            .contains("under 1 pitch"));

        // 2. Bolt length exceeds blind hole depth -> warns bolt exceeds depth.
        let p_over = plan(
            "thread_pair",
            &json!({"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 12, "length": 15, "diameter": 20}),
            &Settings::default(),
            &mut NoModel,
        )
        .unwrap();
        assert!(p_over.result["warnings"]
            .to_string()
            .contains("exceeds blind hole depth"));

        // 3. Bolt leaves >= 1 pitch (15 - 12 = 3 mm == pitch) -> no bottoming warning, and
        // relief: true emits counterbore relief at diameter + 2*c.
        let p_rel = plan(
            "thread_pair",
            &json!({"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 18, "length": 12, "diameter": 20, "relief": true}),
            &Settings::default(),
            &mut NoModel,
        )
        .unwrap();
        assert!(!p_rel.result["warnings"].to_string().contains("bottom"));
        let hole = &p_rel.commands[1]["params"];
        assert_eq!(hole["type"], "counterbore");
        assert_eq!(hole["cb_diameter"], 20.4);
        assert_eq!(hole["cb_depth"], 6.0);
        assert_eq!(p_rel.result["relief"]["kind"], "counterbore");

        // 4. Without relief, partial tapped hole sets thread_depth.
        let p_td = plan(
            "thread_pair",
            &json!({"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 18, "length": 12, "diameter": 20}),
            &Settings::default(),
            &mut NoModel,
        )
        .unwrap();
        assert_eq!(p_td.commands[1]["params"]["thread_depth"], 12.0);

        // 5. Full bolt shaft length read from model.face_cylinder also triggers bottoming warning.
        let mut map = HashMap::new();
        map.insert(("Bolt".into(), 0), z_cyl(0.0, 0.0, 20.0, 10.0));
        let mut model = CylModel(map);
        let bolt_pick = json!([{"type": "face", "body": "Bolt", "index": 0, "point": [10, 0, 10]}]);
        let p_auto = plan(
            "thread_pair",
            &json!({"bolt_face": bolt_pick, "hole_position": [30, 0, 10], "depth": 15}),
            &Settings::default(),
            &mut model,
        )
        .unwrap();
        assert!(p_auto.result["warnings"]
            .to_string()
            .contains("exceeds blind hole depth"));
    }
}
