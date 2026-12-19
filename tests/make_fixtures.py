"""Regenerate golden fixtures: python tests/make_fixtures.py

Each fixture is {entry, params, settings, batch, result} produced by the Python
generator. The Phase 2 plugin must produce the same commands and results for
the same inputs (see docs/phase2-spec.md, "Parity").
"""
import json
import sys
from dataclasses import asdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "skills" / "printed-threads" / "scripts"))
import make_thread_batch as m  # noqa: E402

CASES = {
    "printed_thread_ext_default": ("printed_thread", {"face": [10, 0, 5], "kind": "external", "diameter": 20}),
    "printed_thread_int_free_left": ("printed_thread", {"face": [0, 10, 0], "kind": "internal", "diameter": 16,
                                                        "fit": "free", "hand": "left", "to_bottom": True}),
    "printed_thread_warnings": ("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 8,
                                                   "pitch": 1.25, "angle": 30, "starts": 2}),
    "thread_pair_nut": ("thread_pair", {"bolt_face": [10, 0, 5], "nut_face": [40, 0, 5], "diameter": 20,
                                        "bolt_body": "Bolt", "nut_body": "Nut"}),
    "thread_pair_hole": ("thread_pair", {"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 15,
                                         "diameter": 20, "fit": "press"}),
    "thread_coupon_default": ("thread_coupon", {}),
    "thread_settings_update": ("thread_settings", {"action": "update", "snug": 0.18}),
}
ERRORS = {
    "err_face": ("printed_thread", {"face": [0, 0], "kind": "external", "diameter": 20}),
    "err_unknown": ("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 20, "bogus": 1}),
    "err_pair_nut": ("thread_pair", {"bolt_face": [0, 0, 0], "diameter": 20}),
}


def main():
    out = HERE / "fixtures"
    out.mkdir(exist_ok=True)
    for name, (entry, params) in CASES.items():
        s = m.Settings()
        r = m.run_entry(entry, params, s)
        doc = {"entry": entry, "params": params, "settings": asdict(m.Settings()), **r}
        (out / f"{name}.json").write_text(json.dumps(doc, indent=2) + "\n")
    for name, (entry, params) in ERRORS.items():
        try:
            m.run_entry(entry, params)
        except m.InputError as e:
            doc = {"entry": entry, "params": params, "error": {"field": e.field, "message": e.message}}
        (out / f"{name}.json").write_text(json.dumps(doc, indent=2) + "\n")


if __name__ == "__main__":
    main()
