#!/usr/bin/env python3
"""FDM-printable threads for SolidCraft: Phase 0 batch generator.

Builds SolidCraft batch JSON ({"commands": [...]}) for the entries in the spec
(printed_thread, thread_pair, thread_coupon, thread_settings) and returns the
structured result an agent needs to check the output without a screenshot.

Usage as a library:
    from make_thread_batch import run_entry
    out = run_entry("thread_pair", {"bolt_face": [10, 0, 5], "nut_face": [40, 0, 5], "diameter": 20})
    out["batch"]    # -> send to solidcraft-cli eval
    out["result"]   # -> {bolt: {...}, nut: {...}, ...}

Usage as a CLI: see `python make_thread_batch.py -h`.

Command names and parameter shapes are checked against SolidCraft (see the
README's "Checked against SolidCraft"). Command names live in COMMANDS; the
designation format lives in designation().
"""
from __future__ import annotations

import argparse
import json
import math
import shutil
import subprocess
import sys
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

# --------------------------------------------------------------------------
# SolidCraft command ids and the parameter shapes used here.
# --------------------------------------------------------------------------
COMMANDS = {
    # All verified against a live SolidCraft session (headless).
    "thread": "solid.thread",
    "hole": "solid.hole",              # position, diameter (= thread minor_d), depth?, thread (designation str), modeled
    "param_add": "parameters.add",     # {name, expression, unit}; ERRORS if the parameter exists -> --no-params
    "param_set": "parameters.change",  # {name, expression}
    "clearance": "inspect.clearance",  # {bodies: [BODY names]}, not feature names
    "cylinder": "solid.cylinder",      # {base, diameter, height, operation, body_name?, targets?}
}

FITS = ("press", "snug", "free")
PARAM_NAMES = {
    "press": "thread_clearance_press",
    "snug": "thread_clearance_snug",
    "free": "thread_clearance_free",
    "angle": "thread_angle",
    "pitch": "thread_pitch_default",
}
DEFAULT_SETTINGS_FILE = "thread_settings.json"


# --------------------------------------------------------------------------
# Settings (printer + clearance table). Mirrors the document parameters.
# --------------------------------------------------------------------------
@dataclass
class Settings:
    clearance: dict = field(default_factory=lambda: {"press": 0.10, "snug": 0.20, "free": 0.30})
    angle: float = 80.0          # deg, included
    pitch: float = 3.0           # mm
    nozzle: float = 0.4          # mm
    layer: float = 0.2           # mm
    # "baked": numeric diameter in the designation (safe default).
    # "expression": kept only to give a clear error; SolidCraft rejects expressions
    # inside a thread designation.
    designation_mode: str = "baked"
    emit_parameters: bool = True  # prepend parameters.add for the named params

    @classmethod
    def load(cls, path: str | Path | None) -> "Settings":
        if path is None or not Path(path).exists():
            return cls()
        data = json.loads(Path(path).read_text())
        s = cls()
        for k, v in data.items():
            if not hasattr(s, k):
                raise InputError("settings", f"unknown key '{k}' in {path}")
            setattr(s, k, v)
        return s

    def save(self, path: str | Path) -> None:
        Path(path).write_text(json.dumps(asdict(self), indent=2) + "\n")


class InputError(ValueError):
    """Bad input. `field` names the offending input."""

    def __init__(self, field_name: str, message: str):
        super().__init__(f"{field_name}: {message}")
        self.field = field_name
        self.message = message


# --------------------------------------------------------------------------
# Input schemas: one table drives validation, defaults and the JSON schema
# exported for agents (design principle 1).
# --------------------------------------------------------------------------
_AXIS = {"type": "axis", "default": "Z",
         "desc": "X | Y | Z | [x,y,z]. Used only for the overhang warning."}
_COMMON_THREAD = {
    "diameter": {"type": "number", "required": True, "gt": 0,
                 "desc": "Nominal major diameter, mm. Required in Phase 0 (the batch "
                         "generator cannot read the face size; the plugin will)."},
    "pitch": {"type": "number", "gt": 0, "desc": "mm. Default: thread_pitch_default."},
    "angle": {"type": "number", "min": 20, "max": 90,
              "desc": "Included flank angle, deg. Default: thread_angle. 60..90 recommended."},
    "fit": {"type": "enum", "enum": list(FITS), "default": "snug"},
    "clearance_mm": {"type": "number", "min": 0, "max": 2,
                     "desc": "Overrides fit. Applied to the diameter of each part (see README)."},
    "hand": {"type": "enum", "enum": ["right", "left"], "default": "right"},
    "starts": {"type": "integer", "min": 1, "max": 8, "default": 1},
    "print_axis": _AXIS,
    "thread_axis": {**_AXIS, "desc": "Thread axis direction in the design. Default Z."},
}

FIELDS: dict[str, dict[str, dict]] = {
    "printed_thread": {
        "face": {"type": "point", "required": True, "desc": "Point on the cylindrical face (shaft or hole)."},
        "kind": {"type": "enum", "enum": ["external", "internal"], "required": True},
        "length": {"type": "num_expr", "gt": 0, "desc": "mm or expression. Omit for full face."},
        **_COMMON_THREAD,
        "tip": {"type": "enum", "enum": ["none", "start", "both"],
                "desc": "Default: start for external, none for internal."},
        "chamfer_depth": {"type": "num_expr", "min": 0},
        "to_bottom": {"type": "boolean", "desc": "Blind hole thread runs to the floor. Set true for blind holes."},
        "ease_out": {"type": "num_expr", "desc": "Passed through to solid.thread. Default: none."},
        "from": {"type": "point", "desc": "Point near the end the thread starts from. Needed when both ends are "
                                          "free (with offset) or the start end is not the free end."},
        "offset": {"type": "num_expr", "desc": "Helix phase shift along the axis, mm (solid.thread offset). "
                                               "Seat a nut on a bolt by matching phase; needs from."},
        "name": {"type": "string"},
    },
    "thread_pair": {
        "bolt_face": {"type": "point", "required": True},
        "nut_face": {"type": "point", "desc": "Point on the nut's bore. Give this OR hole_position+depth."},
        "bolt_body": {"type": "string", "desc": "Body name of the bolt; with nut_body enables inspect.clearance."},
        "nut_body": {"type": "string", "desc": "Body name of the nut."},
        "hole_position": {"type": "point", "desc": "Tapped-hole centre on the entry face."},
        "depth": {"type": "num_expr", "gt": 0, "desc": "Tapped-hole depth, mm. Needed with hole_position."},
        "length": {"type": "num_expr", "gt": 0, "desc": "Thread length, mm. Omit for full face."},
        **_COMMON_THREAD,
        "name": {"type": "string", "desc": "Base name; ' bolt'/' nut' is appended."},
    },
    "thread_coupon": {
        "diameter": {"type": "number", "gt": 0, "default": 12.0},
        "pitch": {"type": "number", "gt": 0},
        "angle": {"type": "number", "min": 20, "max": 90},
        "clearances": {"type": "number_list", "desc": "mm values. Default 0.05..0.35 step 0.05."},
        "length": {"type": "number", "gt": 0, "default": 12.0, "desc": "Bolt shaft length, mm."},
        "nut_height": {"type": "number", "gt": 0, "default": 8.0},
        "wall": {"type": "number", "gt": 0, "default": 4.0, "desc": "Nut wall / head overhang, mm."},
        "gap": {"type": "number", "min": 0, "default": 6.0, "desc": "Space between parts, mm."},
        "origin": {"type": "point", "default": [0.0, 0.0, 0.0]},
        "labels": {"type": "enum", "enum": ["names"], "default": "names",
                   "desc": "Clearance in feature names only (solid.text does not exist; engraving needs sketch.text + extrude)."},
        "hand": {"type": "enum", "enum": ["right", "left"], "default": "right"},
        "print_axis": _AXIS,
    },
    "thread_settings": {
        "action": {"type": "enum", "enum": ["read", "update"], "default": "read"},
        "press": {"type": "number", "min": 0, "max": 2},
        "snug": {"type": "number", "min": 0, "max": 2},
        "free": {"type": "number", "min": 0, "max": 2},
        "angle": {"type": "number", "min": 20, "max": 90},
        "pitch": {"type": "number", "gt": 0},
        "nozzle": {"type": "number", "gt": 0},
        "layer": {"type": "number", "gt": 0},
    },
}


def _is_num(v: Any) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def _check_range(name: str, v: float, spec: dict) -> None:
    if "gt" in spec and not v > spec["gt"]:
        raise InputError(name, f"must be > {spec['gt']}, got {v}")
    if "min" in spec and v < spec["min"]:
        raise InputError(name, f"must be >= {spec['min']}, got {v}")
    if "max" in spec and v > spec["max"]:
        raise InputError(name, f"must be <= {spec['max']}, got {v}")


def _axis(name: str, v: Any) -> list[float]:
    if isinstance(v, str):
        key = v.strip().upper().lstrip("+")
        if key in ("X", "Y", "Z"):
            return [float(key == "X"), float(key == "Y"), float(key == "Z")]
        raise InputError(name, f"expected X, Y, Z or [x,y,z], got '{v}'")
    if isinstance(v, list) and len(v) == 3 and all(_is_num(c) for c in v):
        n = math.sqrt(sum(c * c for c in v))
        if n == 0:
            raise InputError(name, "vector must be non-zero")
        return [c / n for c in v]
    raise InputError(name, f"expected X, Y, Z or [x,y,z], got {v!r}")


def validate(entry: str, params: dict) -> dict:
    """Return params with defaults filled. Raises InputError naming the bad input."""
    if entry not in FIELDS:
        raise InputError("entry", f"unknown entry '{entry}', expected one of {sorted(FIELDS)}")
    if not isinstance(params, dict):
        raise InputError("params", "must be a JSON object")
    spec = FIELDS[entry]
    unknown = sorted(set(params) - set(spec))
    if unknown:
        raise InputError(unknown[0], f"unknown input for {entry}; allowed: {sorted(spec)}")
    out: dict[str, Any] = {}
    for name, fs in spec.items():
        if name not in params or params[name] is None:
            if fs.get("required"):
                raise InputError(name, "required")
            if "default" in fs:
                out[name] = fs["default"]
            continue
        v, t = params[name], fs["type"]
        if t == "number":
            if not _is_num(v):
                raise InputError(name, f"expected a number, got {v!r}")
            _check_range(name, float(v), fs)
            v = float(v)
        elif t == "integer":
            if not (isinstance(v, int) and not isinstance(v, bool)):
                raise InputError(name, f"expected an integer, got {v!r}")
            _check_range(name, v, fs)
        elif t == "num_expr":
            if _is_num(v):
                _check_range(name, float(v), fs)
                v = float(v)
            elif not (isinstance(v, str) and v.strip()):
                raise InputError(name, f"expected a number or expression string, got {v!r}")
        elif t == "enum":
            if v not in fs["enum"]:
                raise InputError(name, f"expected one of {fs['enum']}, got {v!r}")
        elif t == "boolean":
            if not isinstance(v, bool):
                raise InputError(name, f"expected true/false, got {v!r}")
        elif t == "string":
            if not (isinstance(v, str) and v.strip()):
                raise InputError(name, "expected a non-empty string")
        elif t == "point":
            if not (isinstance(v, list) and len(v) == 3 and all(_is_num(c) for c in v)):
                raise InputError(name, f"expected [x, y, z] in mm, got {v!r}")
            v = [float(c) for c in v]
        elif t == "axis":
            _axis(name, v)
        elif t == "number_list":
            if not (isinstance(v, list) and v and all(_is_num(c) and 0 <= c <= 2 for c in v)):
                raise InputError(name, "expected a non-empty list of numbers in 0..2 mm")
            v = [float(c) for c in v]
        out[name] = v
    return out


def json_schema(entry: str) -> dict:
    """Strict JSON schema for an entry (agent tool input_schema)."""
    tmap = {
        "number": {"type": "number"},
        "integer": {"type": "integer"},
        "num_expr": {"type": ["number", "string"]},
        "boolean": {"type": "boolean"},
        "string": {"type": "string"},
        "point": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
        "axis": {"oneOf": [{"type": "string", "enum": ["X", "Y", "Z"]},
                           {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}]},
        "number_list": {"type": "array", "items": {"type": "number", "minimum": 0, "maximum": 2}, "minItems": 1},
    }
    props, req = {}, []
    for name, fs in FIELDS[entry].items():
        p = dict(tmap.get(fs["type"], {}))
        if fs["type"] == "enum":
            p = {"type": "string", "enum": fs["enum"]}
        if fs["type"] in ("number", "integer"):
            if "min" in fs:
                p["minimum"] = fs["min"]
            if "gt" in fs:
                p["exclusiveMinimum"] = fs["gt"]
            if "max" in fs:
                p["maximum"] = fs["max"]
        if "default" in fs:
            p["default"] = fs["default"]
        if "desc" in fs:
            p["description"] = fs["desc"]
        props[name] = p
        if fs.get("required"):
            req.append(name)
    return {"type": "object", "properties": props, "required": req, "additionalProperties": False}


# --------------------------------------------------------------------------
# Geometry
# --------------------------------------------------------------------------
def fmt(x: float) -> str:
    """19.8 -> '19.8', 20.0 -> '20', 0.05 -> '0.05'."""
    s = f"{round(float(x), 4):.4f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def drill_diameter(minor: float) -> float:
    """The drill solid.hole accepts for a custom thread: the minor diameter to the nearest
    0.001 mm (half up). SolidCraft refuses anything else: M12.05x1.75x80, minor 10.74652,
    takes 10.747."""
    return math.floor(minor * 1000 + 0.5) / 1000


def profile(d: float, pitch: float, angle: float) -> dict:
    """Basic symmetric-V profile built like ISO 68-1, generalised to any angle.

    H = P / (2 tan(a/2)); crest flat P/8, root flat P/4 (external basic profile).
    d2 = d - 0.75 H, d1 = d - 1.25 H. For a = 60 this is ISO 68-1 exactly.
    Matches the diameters and flats SolidCraft models for a custom thread.
    """
    h = pitch / (2.0 * math.tan(math.radians(angle) / 2.0))
    return {
        "major_d": d,
        "pitch_d": d - 0.75 * h,
        "minor_d": d - 1.25 * h,
        "depth": 0.625 * h,
        "crest_flat": pitch / 8.0,
        "root_flat": pitch / 4.0,
    }


def overhang_deg(angle: float, thread_axis: list[float], print_axis: list[float]) -> float:
    """Worst flank overhang, degrees from vertical.

    A flank's normal lies at a/2 from the thread axis. With phi = angle between
    thread axis and print (build) axis, the worst downward flank is at
    90 - |a/2 - phi|. phi=0 (vertical axis) gives 90 - a/2.
    """
    dot = abs(sum(a * b for a, b in zip(thread_axis, print_axis)))
    phi = math.degrees(math.acos(min(1.0, dot)))
    return 90.0 - abs(angle / 2.0 - phi)


# --------------------------------------------------------------------------
# Build context: collects commands, dedupes parameters, keeps names unique.
# --------------------------------------------------------------------------
class Ctx:
    def __init__(self, settings: Settings | None = None):
        self.s = settings or Settings()
        self.params: dict[str, dict] = {}
        self.commands: list[dict] = []
        self._names: set[str] = set()

    def name(self, base: str) -> str:
        n, i = base, 2
        while n in self._names:
            n, i = f"{base} #{i}", i + 1
        self._names.add(n)
        return n

    def need_param(self, key: str) -> str:
        pname = PARAM_NAMES[key]
        if pname not in self.params:
            if key in FITS:
                val, unit = self.s.clearance[key], "mm"
            elif key == "angle":
                val, unit = self.s.angle, "deg"
            else:
                val, unit = self.s.pitch, "mm"
            self.params[pname] = {"name": pname, "expression": fmt(val), "unit": unit}
        return pname

    def cmd(self, key: str, params: dict) -> None:
        self.commands.append({"command": COMMANDS[key], "params": params})

    def batch(self) -> dict:
        pre = []
        if self.s.emit_parameters:
            pre = [{"command": COMMANDS["param_add"], "params": p} for p in self.params.values()]
        return {"commands": pre + self.commands}


def designation(ctx: Ctx, d: float, c: float, sign: int, pitch: float, angle: float,
                fit_param: str | None, pitch_param: str | None, angle_param: str | None) -> str:
    """Custom designation with clearance applied to the diameter (spec section 5).

    sign = -1 external (d - c), +1 internal (d + c).
    """
    if ctx.s.designation_mode == "expression" and fit_param:
        op = "-" if sign < 0 else "+"
        dia = f"({fmt(d)} {op} {fit_param})"
        p = f"({pitch_param})" if pitch_param else fmt(pitch)
        a = f"({angle_param})" if angle_param else fmt(angle)
        return f"Custom {dia}x{p}x{a}"
    return f"Custom {fmt(d + sign * c)}x{fmt(pitch)}x{fmt(angle)}"


def _resolve(ctx: Ctx, p: dict) -> dict:
    """Shared pitch/angle/clearance resolution + warnings."""
    s = ctx.s
    if s.designation_mode == "expression":
        raise InputError("designation_mode", "SolidCraft rejects expressions in a thread designation "
                         "('unknown custom thread'); a custom thread is 'Custom <d>x<P>x<angle>' with numbers. "
                         "Use 'baked'.")
    pitch = p.get("pitch") if p.get("pitch") is not None else s.pitch
    angle = p.get("angle") if p.get("angle") is not None else s.angle
    expr = s.designation_mode == "expression"
    pitch_param = ctx.need_param("pitch") if p.get("pitch") is None else None
    angle_param = ctx.need_param("angle") if p.get("angle") is None else None
    fit = p.get("fit", "snug")
    if p.get("clearance_mm") is not None:
        c, fit_param, fit_label = p["clearance_mm"], None, f"c{fmt(p['clearance_mm'])}"
    else:
        if fit not in s.clearance:
            raise InputError("fit", f"no clearance value for '{fit}' in settings")
        c, fit_param, fit_label = float(s.clearance[fit]), ctx.need_param(fit), fit
    if not expr:
        pitch_param = angle_param = None

    warnings = []
    min_pitch = 5 * s.nozzle
    if pitch < min_pitch:
        warnings.append(f"pitch {fmt(pitch)} mm is below {fmt(min_pitch)} mm (5x the {fmt(s.nozzle)} mm "
                        f"nozzle): flanks will not resolve cleanly; use >= {fmt(min_pitch)} mm")
    if not 60 <= angle <= 90:
        warnings.append(f"angle {fmt(angle)} deg is outside the recommended 60..90 deg")
    starts = p.get("starts", 1)
    if starts > 1:
        warnings.append(f"{starts} starts: lead = {fmt(starts * pitch)} mm per turn")
    if starts > 4:
        warnings.append("more than 4 starts: shallow helix angle limits holding strength")
    if c == 0:
        warnings.append("clearance is 0: printed parts will likely fuse or bind")
    if expr and fit_param is None:
        warnings.append("clearance_mm override is baked in; it will not follow thread_clearance_* parameters")
    return {"pitch": pitch, "angle": angle, "c": c, "fit_param": fit_param, "fit_label": fit_label,
            "pitch_param": pitch_param, "angle_param": angle_param, "warnings": warnings,
            "clearance_source": ("param:" + fit_param) if (expr and fit_param) else "baked"}


def _result(feature: str, kind: str, d: float, r: dict, sign: int, p: dict, ctx: Ctx,
            extra_warn: list[str] | None = None) -> dict:
    prof = profile(d + sign * r["c"], r["pitch"], r["angle"])
    warnings = list(r["warnings"]) + list(extra_warn or [])
    if prof["minor_d"] <= 0:
        raise InputError("diameter", f"{fmt(d)} mm is too small for pitch {fmt(r['pitch'])} mm "
                                     f"at {fmt(r['angle'])} deg (minor diameter <= 0)")
    if prof["depth"] < 2 * ctx.s.nozzle:
        warnings.append(f"thread depth {fmt(prof['depth'])} mm is under 2 nozzle widths; "
                        f"increase pitch or reduce angle")
    oh = overhang_deg(r["angle"], _axis("thread_axis", p.get("thread_axis", "Z")),
                      _axis("print_axis", p.get("print_axis", "Z")))
    if oh > 60:
        warnings.append(f"flank overhang {fmt(oh)} deg from vertical: poor; increase angle "
                        f"or print with the thread axis horizontal")
    elif oh > 50:
        warnings.append(f"flank overhang {fmt(oh)} deg from vertical: marginal")
    return {
        "feature": feature,
        "kind": kind,
        "major_d": round(prof["major_d"], 4),
        "minor_d": round(prof["minor_d"], 4),
        "pitch_d": round(prof["pitch_d"], 4),
        "thread_depth": round(prof["depth"], 4),
        "pitch": r["pitch"],
        "angle": r["angle"],
        "clearance_mm": r["c"],
        "clearance_source": r["clearance_source"],
        "overhang_deg": round(oh, 2),
        "warnings": warnings,
    }


# --------------------------------------------------------------------------
# Entries
# --------------------------------------------------------------------------
def _printed_thread(ctx: Ctx, p: dict) -> dict:
    ext = p["kind"] == "external"
    sign = -1 if ext else 1
    d = p["diameter"]
    r = _resolve(ctx, p)
    feature = ctx.name(p.get("name") or
                       f"M{fmt(d)}x{fmt(r['pitch'])} {r['fit_label']} thread ({'ext' if ext else 'int'})")
    des = designation(ctx, d, r["c"], sign, r["pitch"], r["angle"],
                      r["fit_param"], r["pitch_param"], r["angle_param"])
    tp: dict[str, Any] = {
        "face": p["face"],
        "series": "custom",
        "designation": des,
        "modeled": True,
        "hand": p.get("hand", "right"),
        "starts": p.get("starts", 1),
        "tip": p.get("tip") or ("start" if ext else "none"),
        "name": feature,
    }
    for k in ("length", "chamfer_depth", "to_bottom", "ease_out", "from", "offset"):
        if p.get(k) is not None:
            tp[k] = p[k]
    ctx.cmd("thread", tp)
    extra = []
    if not ext and p.get("to_bottom") is None:
        extra.append("internal thread: set to_bottom=true if this is a blind hole")
    return _result(feature, p["kind"], d, r, sign, p, ctx, extra)


def _tapped_hole(ctx: Ctx, p: dict, d: float, base: str, through: bool = False) -> dict:
    r = _resolve(ctx, p)
    feature = ctx.name(base)
    des = designation(ctx, d, r["c"], +1, r["pitch"], r["angle"],
                      r["fit_param"], r["pitch_param"], r["angle_param"])
    minor = profile(d + r["c"], r["pitch"], r["angle"])["minor_d"]
    hp: dict[str, Any] = {
        "position": p["hole_position"],
        "diameter": drill_diameter(minor),
        "thread": des,
        "modeled": True,
        "name": feature,
    }
    # solid.hole takes `hand` but ignores `starts`, so a multi-start tapped hole is refused.
    if p.get("starts", 1) != 1:
        raise InputError("starts", "a tapped hole has one start; thread a nut bore (nut_face) for more")
    if p.get("hand", "right") != "right":
        hp["hand"] = p["hand"]
    if not through:
        hp["depth"] = p["depth"]  # omitted = through all
    ctx.cmd("hole", hp)
    return _result(feature, "internal", d, r, +1, p, ctx)


def _thread_pair(ctx: Ctx, p: dict) -> dict:
    has_nut, has_hole = p.get("nut_face") is not None, p.get("hole_position") is not None
    if has_nut == has_hole:
        raise InputError("nut_face", "give exactly one of nut_face or hole_position (+ depth)")
    if has_hole and p.get("depth") is None:
        raise InputError("depth", "required with hole_position")
    d = p["diameter"]
    shared = {k: p[k] for k in ("diameter", "pitch", "angle", "fit", "clearance_mm", "hand",
                                "starts", "print_axis", "thread_axis", "length") if p.get(k) is not None}
    pitch = p.get("pitch") or ctx.s.pitch
    fit_label = f"c{fmt(p['clearance_mm'])}" if p.get("clearance_mm") is not None else p.get("fit", "snug")
    base = p.get("name") or f"M{fmt(d)}x{fmt(pitch)} {fit_label}"

    bolt = _printed_thread(ctx, {**shared, "face": p["bolt_face"], "kind": "external",
                                 "name": f"{base} bolt"})
    if has_nut:
        nut = _printed_thread(ctx, {**shared, "face": p["nut_face"], "kind": "internal",
                                    "name": f"{base} nut"})
        nut["warnings"] = [w for w in nut["warnings"] if not w.startswith("internal thread: set to_bottom")]
    else:
        hole_p = {**shared, "hole_position": p["hole_position"], "depth": p["depth"]}
        nut = _tapped_hole(ctx, hole_p, d, f"{base} tapped hole")

    check = ctx.name(f"{base} clearance check")
    warnings = []
    if p.get("bolt_body") and p.get("nut_body"):
        ctx.cmd("clearance", {"bodies": [p["bolt_body"], p["nut_body"]]})
    else:
        warnings.append("no clearance check emitted: give bolt_body and nut_body (body names)")
    gap = round(nut["pitch_d"] - bolt["pitch_d"], 4)
    warnings.append("the two helices must be in phase (seat the nut with solid.thread from+offset); "
                    "inspect.clearance reports overlap otherwise, and may abort ('intersection loop is "
                    "left open') when they are in phase")
    if gap <= 0:
        warnings.append("no diametral gap between bolt and nut: they will interfere")
    return {"bolt": bolt, "nut": nut, "diametral_gap_mm": gap,
            "radial_gap_mm": round(gap / 2, 4), "clearance_check": check,
            "expect": "inspect.clearance reports no overlap", "warnings": warnings}


def _thread_coupon(ctx: Ctx, p: dict) -> dict:
    d, L, nh, wall, gap = p["diameter"], p["length"], p["nut_height"], p["wall"], p["gap"]
    cl = p.get("clearances") or [round(0.05 * i, 2) for i in range(1, 8)]
    ox, oy, oz = p["origin"]
    pitch = p.get("pitch") or ctx.s.pitch
    angle = p.get("angle") or ctx.s.angle
    outer_r = d / 2 + wall
    head_h = 4.0
    step = 2 * outer_r + gap
    row = 2 * outer_r + gap
    pairs, warnings = [], []
    for i, c in enumerate(cl):
        x, tag = ox + i * step, f"coupon c{fmt(c)}"
        # bolt: head + shaft
        ctx.cmd("cylinder", {"base": [x, oy, oz], "axis": "Z", "diameter": 2 * outer_r,
                             "height": head_h, "operation": "new", "body_name": ctx.name(f"{tag} bolt"),
                             "name": ctx.name(f"{tag} bolt head")})
        ctx.cmd("cylinder", {"base": [x, oy, oz + head_h], "axis": "Z", "diameter": d,
                             "height": L, "operation": "join", "name": ctx.name(f"{tag} bolt shaft")})
        tp = {"face": [x + d / 2, oy, oz + head_h + L / 2], "kind": "external", "diameter": d,
              "pitch": pitch, "angle": angle, "clearance_mm": c, "hand": p["hand"],
              "print_axis": p["print_axis"], "name": f"{tag} bolt thread",
              "from": [x, oy, oz + head_h + L]}  # free end; the head end is not free
        bolt = _printed_thread(ctx, tp)
        # nut: blank + tapped through-hole
        ny = oy + row
        ctx.cmd("cylinder", {"base": [x, ny, oz], "axis": "Z", "diameter": 2 * outer_r,
                             "height": nh, "operation": "new", "body_name": ctx.name(f"{tag} nut"),
                             "name": ctx.name(f"{tag} nut blank")})
        nut = _tapped_hole(ctx, {"hole_position": [x, ny, oz + nh], "pitch": pitch, "angle": angle,
                                 "clearance_mm": c, "hand": p["hand"], "print_axis": p["print_axis"]},
                           d, f"{tag} nut thread", through=True)
        # per-pair warnings are identical; keep them once at coupon level
        for w in bolt.pop("warnings") + nut.pop("warnings"):
            if w not in warnings and not w.startswith("clearance_mm override is baked"):
                warnings.append(w)
        pairs.append({"clearance_mm": c, "bolt": bolt, "nut": nut})
    w = (len(cl) - 1) * step + 2 * outer_r
    h = row + 2 * outer_r
    if max(w, h) > 220:
        warnings.append(f"footprint {fmt(w)} x {fmt(h)} mm may not fit the bed; use fewer clearances")
    return {"pairs": pairs, "footprint_mm": [round(w, 2), round(h, 2)],
            "how_to_use": "Print, then find the tightest pair that turns by hand. Use its clearance "
                          "for 'snug', one step tighter for 'press', two steps looser for 'free'.",
            "warnings": warnings}


def _thread_settings(ctx: Ctx, p: dict, settings_path: str | Path | None) -> dict:
    s = ctx.s
    changed = {}
    if p["action"] == "update":
        for k in FITS:
            if p.get(k) is not None:
                s.clearance[k] = p[k]
                changed[PARAM_NAMES[k]] = (p[k], "mm")
        for k, unit in (("angle", "deg"), ("pitch", "mm")):
            if p.get(k) is not None:
                setattr(s, k, p[k])
                changed[PARAM_NAMES[k]] = (p[k], unit)
        for k in ("nozzle", "layer"):
            if p.get(k) is not None:
                setattr(s, k, p[k])
        if not changed and p.get("nozzle") is None and p.get("layer") is None:
            raise InputError("action", "update needs at least one value to change")
        for pname, (val, unit) in changed.items():  # verified: parameters.change {name, expression}
            ctx.cmd("param_set", {"name": pname, "expression": fmt(val)})
        if settings_path:
            s.save(settings_path)
    elif any(p.get(k) is not None for k in FIELDS["thread_settings"] if k != "action"):
        raise InputError("action", "values given but action is 'read'; use action='update'")
    return {"parameters": {PARAM_NAMES[k]: s.clearance[k] for k in FITS}
            | {PARAM_NAMES["angle"]: s.angle, PARAM_NAMES["pitch"]: s.pitch},
            "printer": {"nozzle": s.nozzle, "layer": s.layer},
            "designation_mode": s.designation_mode,
            "updated": sorted(changed), "warnings": []}


def run_entry(entry: str, params: dict, settings: Settings | None = None,
              ctx: Ctx | None = None, settings_path: str | Path | None = None) -> dict:
    """Validate, build commands, return {"batch": {...}, "result": {...}}.

    Pass a shared ctx to accumulate several entries into one batch (one undo step).
    """
    own = ctx is None
    ctx = ctx or Ctx(settings)
    p = validate(entry, params)
    if entry == "printed_thread":
        result = _printed_thread(ctx, p)
    elif entry == "thread_pair":
        result = _thread_pair(ctx, p)
    elif entry == "thread_coupon":
        result = _thread_coupon(ctx, p)
    else:
        result = _thread_settings(ctx, p, settings_path)
    return {"batch": ctx.batch() if own else None, "result": result}


def run_many(items: list[dict], settings: Settings | None = None,
             settings_path: str | Path | None = None) -> dict:
    """items: [{"entry": ..., "params": {...}}, ...] -> one batch, list of results."""
    if not isinstance(items, list) or not items:
        raise InputError("items", "expected a non-empty list of {entry, params}")
    ctx = Ctx(settings)
    results = []
    for i, it in enumerate(items):
        if not isinstance(it, dict) or "entry" not in it:
            raise InputError(f"items[{i}]", "expected {\"entry\": ..., \"params\": {...}}")
        try:
            results.append(run_entry(it["entry"], it.get("params", {}), ctx=ctx,
                                     settings_path=settings_path)["result"])
        except InputError as e:
            raise InputError(f"items[{i}].{e.field}", e.message) from None
    return {"batch": ctx.batch(), "result": results}


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------
def _run_cli(batch_path: Path, cli: str, save: str | None) -> int:
    exe = shutil.which(cli)
    if not exe:
        print(f"error: '{cli}' not found on PATH", file=sys.stderr)
        return 3
    # eval builds and measures without writing; run writes the design with --save.
    cmd = [exe, "run", str(batch_path), "--save", save] if save else [exe, "eval", str(batch_path)]
    print("running:", " ".join(cmd), file=sys.stderr)
    return subprocess.call(cmd)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0],
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("entry", choices=[*FIELDS, "batch", "schema"],
                    help="entry to build; 'batch' takes a list of {entry, params}; "
                         "'schema' prints the JSON schemas")
    src = ap.add_mutually_exclusive_group()
    src.add_argument("--params", help="JSON object (or list for 'batch')")
    src.add_argument("--params-file", help="file holding the JSON")
    ap.add_argument("--settings", default=DEFAULT_SETTINGS_FILE,
                    help=f"settings JSON (default ./{DEFAULT_SETTINGS_FILE}, used if present)")
    ap.add_argument("--mode", choices=["baked", "expression"], help="override designation_mode")
    ap.add_argument("--no-params", action="store_true", help="do not prepend parameters.add commands")
    ap.add_argument("-o", "--out", help="write batch JSON here; result goes to stdout")
    ap.add_argument("--run", action="store_true", help="pipe the batch to solidcraft-cli eval (needs -o)")
    ap.add_argument("--cli", default="solidcraft-cli")
    ap.add_argument("--save", help="pass --save FILE.sc to solidcraft-cli")
    a = ap.parse_args(argv)

    if a.entry == "schema":
        print(json.dumps({e: json_schema(e) for e in FIELDS}, indent=2))
        return 0
    try:
        raw = a.params if a.params is not None else (
            Path(a.params_file).read_text() if a.params_file else "{}")
        try:
            params = json.loads(raw)
        except json.JSONDecodeError as e:
            raise InputError("params", f"invalid JSON: {e}") from None
        s = Settings.load(a.settings)
        if a.mode:
            s.designation_mode = a.mode
        if a.no_params:
            s.emit_parameters = False
        if a.entry == "batch":
            out = run_many(params, s, settings_path=a.settings)
        else:
            out = run_entry(a.entry, params, s, settings_path=a.settings)
    except InputError as e:
        print(json.dumps({"error": {"field": e.field, "message": e.message}}, indent=2))
        return 2

    if a.out:
        Path(a.out).write_text(json.dumps(out["batch"], indent=2) + "\n")
        print(json.dumps(out["result"], indent=2))
        if a.run:
            return _run_cli(Path(a.out), a.cli, a.save)
    else:
        if a.run:
            print("error: --run needs -o FILE", file=sys.stderr)
            return 2
        print(json.dumps(out, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
