import json
import math
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "skills" / "printed-threads" / "scripts"))

import make_thread_batch as m  # noqa: E402


def cmds(batch, name):
    return [c for c in batch["commands"] if c["command"] == m.COMMANDS[name]]


class Geometry(unittest.TestCase):
    def test_iso60_matches_iso68(self):
        p = m.profile(20, 2.5, 60)
        H = 0.8660254 * 2.5
        self.assertAlmostEqual(p["pitch_d"], 20 - 0.75 * H, places=5)   # 18.376
        self.assertAlmostEqual(p["minor_d"], 20 - 1.0825 * 2.5, places=3)

    def test_overhang(self):
        Z, X = [0, 0, 1], [1, 0, 0]
        self.assertAlmostEqual(m.overhang_deg(60, Z, Z), 60)
        self.assertAlmostEqual(m.overhang_deg(90, Z, Z), 45)
        self.assertAlmostEqual(m.overhang_deg(30, Z, Z), 75)
        self.assertAlmostEqual(m.overhang_deg(30, X, Z), 15)  # horizontal axis: fine

    def test_fmt(self):
        self.assertEqual(m.fmt(19.8), "19.8")
        self.assertEqual(m.fmt(20.0), "20")
        self.assertEqual(m.fmt(0.05), "0.05")


class PrintedThread(unittest.TestCase):
    def test_external_offsets_down_internal_up(self):
        e = m.run_entry("printed_thread", {"face": [10, 0, 5], "kind": "external", "diameter": 20})
        i = m.run_entry("printed_thread", {"face": [10, 0, 5], "kind": "internal", "diameter": 20})
        self.assertEqual(cmds(e["batch"], "thread")[0]["params"]["designation"], "Custom 19.8x3x80")
        self.assertEqual(cmds(i["batch"], "thread")[0]["params"]["designation"], "Custom 20.2x3x80")
        self.assertEqual(e["result"]["major_d"], 19.8)
        self.assertEqual(cmds(e["batch"], "thread")[0]["params"]["tip"], "start")
        self.assertEqual(cmds(i["batch"], "thread")[0]["params"]["tip"], "none")
        self.assertTrue(all(c["params"]["modeled"] for c in cmds(e["batch"], "thread")))

    def test_result_shape(self):
        r = m.run_entry("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 20})["result"]
        for k in ("feature", "kind", "major_d", "minor_d", "pitch_d", "clearance_mm", "overhang_deg", "warnings"):
            self.assertIn(k, r)
        self.assertEqual(r["feature"], "M20x3 snug thread (ext)")

    def test_fit_and_override(self):
        r = m.run_entry("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 10,
                                           "fit": "free"})["result"]
        self.assertEqual(r["clearance_mm"], 0.30)
        r = m.run_entry("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 10,
                                           "clearance_mm": 0.15})["result"]
        self.assertEqual(r["clearance_mm"], 0.15)
        self.assertIn("c0.15", r["feature"])

    def test_warnings(self):
        r = m.run_entry("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 8,
                                           "pitch": 1.25, "angle": 30, "starts": 2})["result"]
        w = " | ".join(r["warnings"])
        self.assertIn("below 2 mm", w)
        self.assertIn("outside the recommended", w)
        self.assertIn("poor", w)
        self.assertIn("lead = 2.5", w)

    def test_expression_mode_refused(self):
        # SolidCraft rejects expressions inside a designation ('unknown custom thread')
        s = m.Settings(designation_mode="expression")
        with self.assertRaises(m.InputError) as cm:
            m.run_entry("printed_thread", {"face": [0, 0, 0], "kind": "internal", "diameter": 20}, s)
        self.assertEqual(cm.exception.field, "designation_mode")

    def test_no_params(self):
        out = m.run_entry("printed_thread", {"face": [0, 0, 0], "kind": "external", "diameter": 20},
                          m.Settings(emit_parameters=False))
        self.assertEqual(cmds(out["batch"], "param_add"), [])


class Errors(unittest.TestCase):
    def check(self, entry, params, fld):
        with self.assertRaises(m.InputError) as cm:
            m.run_entry(entry, params)
        self.assertEqual(cm.exception.field, fld)

    def test_errors_name_the_field(self):
        base = {"face": [0, 0, 0], "kind": "external", "diameter": 20}
        self.check("printed_thread", {**base, "face": [0, 0]}, "face")
        self.check("printed_thread", {**base, "kind": "outer"}, "kind")
        self.check("printed_thread", {**base, "angle": 120}, "angle")
        self.check("printed_thread", {**base, "starts": 9}, "starts")
        self.check("printed_thread", {**base, "bogus": 1}, "bogus")
        self.check("printed_thread", {"face": [0, 0, 0], "kind": "external"}, "diameter")
        self.check("printed_thread", {**base, "diameter": 2, "pitch": 5, "angle": 30}, "diameter")
        self.check("thread_pair", {"bolt_face": [0, 0, 0], "diameter": 20}, "nut_face")
        self.check("thread_pair", {"bolt_face": [0, 0, 0], "hole_position": [0, 0, 0], "diameter": 20}, "depth")

    def test_run_many_prefixes_index(self):
        with self.assertRaises(m.InputError) as cm:
            m.run_many([{"entry": "printed_thread", "params": {"face": [0, 0, 0], "kind": "x", "diameter": 5}}])
        self.assertEqual(cm.exception.field, "items[0].kind")


class Pair(unittest.TestCase):
    def test_m20_pair_required_inputs_only(self):
        out = m.run_entry("thread_pair", {"bolt_face": [10, 0, 5], "nut_face": [40, 0, 5], "diameter": 20})
        r = out["result"]
        self.assertAlmostEqual(r["diametral_gap_mm"], 0.4)
        self.assertGreater(r["nut"]["minor_d"], r["bolt"]["minor_d"])
        self.assertGreater(r["nut"]["major_d"], r["bolt"]["major_d"])
        self.assertEqual(cmds(out["batch"], "clearance"), [])  # needs body names
        self.assertTrue(any("bolt_body" in w for w in r["warnings"]))
        out2 = m.run_entry("thread_pair", {"bolt_face": [10, 0, 5], "nut_face": [40, 0, 5], "diameter": 20,
                                           "bolt_body": "Body1", "nut_body": "Nut"})
        self.assertEqual(cmds(out2["batch"], "clearance")[0]["params"], {"bodies": ["Body1", "Nut"]})
        # parameters come first, once each
        names = [c["params"]["name"] for c in cmds(out["batch"], "param_add")]
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(out["batch"]["commands"][0]["command"], m.COMMANDS["param_add"])

    def test_tapped_hole(self):
        out = m.run_entry("thread_pair", {"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10],
                                          "depth": 15, "diameter": 20, "fit": "press"})
        h = cmds(out["batch"], "hole")[0]["params"]
        self.assertEqual(h["thread"], "Custom 20.1x3x80")
        self.assertAlmostEqual(h["diameter"], 20.1 - 1.25 * 3 / (2 * m.math.tan(m.math.radians(40))), delta=0.001)
        self.assertEqual(h["depth"], 15)
        self.assertTrue(h["modeled"])

    def test_drill_rounds_to_the_nearest_thousandth(self):
        # Both checked against SolidCraft: the first rounds up, the second down.
        self.assertEqual(m.drill_diameter(m.profile(12.05, 1.75, 80)["minor_d"]), 10.747)
        self.assertEqual(m.drill_diameter(m.profile(12.05, 3.0, 80)["minor_d"]), 9.815)

    def test_tapped_hole_left_hand_and_one_start(self):
        base = {"bolt_face": [0, 0, 0], "hole_position": [30, 0, 10], "depth": 15, "diameter": 20}
        h = cmds(m.run_entry("thread_pair", {**base, "hand": "left"})["batch"], "hole")[0]["params"]
        self.assertEqual(h["hand"], "left")
        self.assertNotIn("starts", h)
        with self.assertRaises(m.InputError) as cm:
            m.run_entry("thread_pair", {**base, "starts": 2})
        self.assertEqual(cm.exception.field, "starts")

    def test_unique_names_in_one_batch(self):
        item = {"entry": "thread_pair", "params": {"bolt_face": [0, 0, 0], "nut_face": [1, 0, 0], "diameter": 20}}
        out = m.run_many([item, item])
        names = [c["params"]["name"] for c in out["batch"]["commands"] if "name" in c["params"]
                 and c["command"] != m.COMMANDS["param_add"]]
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(out["result"][1]["bolt"]["feature"], "M20x3 snug bolt #2")


class Coupon(unittest.TestCase):
    def test_default_coupon(self):
        out = m.run_entry("thread_coupon", {})
        pairs = out["result"]["pairs"]
        self.assertEqual([p["clearance_mm"] for p in pairs], [0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35])
        self.assertEqual(len(cmds(out["batch"], "thread")), 7)
        self.assertEqual(len(cmds(out["batch"], "hole")), 7)
        self.assertLessEqual(max(out["result"]["footprint_mm"]), 220)

    def test_engrave_not_supported(self):
        with self.assertRaises(m.InputError):
            m.run_entry("thread_coupon", {"labels": "engrave"})

    def test_cylinder_shape(self):
        out = m.run_entry("thread_coupon", {"clearances": [0.1]})
        c = cmds(out["batch"], "cylinder")
        self.assertTrue(all("base" in x["params"] and "diameter" in x["params"] for x in c))
        self.assertEqual([x["params"]["operation"] for x in c], ["new", "join", "new"])


class SettingsEntry(unittest.TestCase):
    def test_update_and_read(self):
        s = m.Settings()
        out = m.run_entry("thread_settings", {"action": "update", "snug": 0.18}, s)
        self.assertEqual(out["result"]["updated"], ["thread_clearance_snug"])
        self.assertEqual(cmds(out["batch"], "param_set")[0]["params"]["expression"], "0.18")
        r = m.run_entry("thread_settings", {}, s)["result"]
        self.assertEqual(r["parameters"]["thread_clearance_snug"], 0.18)

    def test_read_with_values_rejected(self):
        with self.assertRaises(m.InputError):
            m.run_entry("thread_settings", {"snug": 0.1})


class Schema(unittest.TestCase):
    def test_schema(self):
        sc = m.json_schema("printed_thread")
        self.assertFalse(sc["additionalProperties"])
        self.assertEqual(set(sc["required"]), {"face", "kind", "diameter"})
        json.dumps({e: m.json_schema(e) for e in m.FIELDS})


class Cli(unittest.TestCase):
    def test_error_exit_code(self):
        import contextlib, io
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = m.main(["printed_thread", "--params", '{"kind":"external"}', "--settings", "/nonexistent"])
        self.assertEqual(rc, 2)
        self.assertEqual(json.loads(buf.getvalue())["error"]["field"], "face")


class Fixtures(unittest.TestCase):
    """Golden fixtures stay in step with the generator (they are the plugin's parity target)."""

    def test_fixtures_current(self):
        from dataclasses import asdict
        fx = Path(__file__).resolve().parent / "fixtures"
        files = sorted(fx.glob("*.json"))
        self.assertTrue(files)
        for f in files:
            doc = json.loads(f.read_text())
            with self.subTest(fixture=f.name):
                if "error" in doc:
                    with self.assertRaises(m.InputError) as cm:
                        m.run_entry(doc["entry"], doc["params"])
                    self.assertEqual(cm.exception.field, doc["error"]["field"])
                else:
                    s = m.Settings(**doc["settings"])
                    r = m.run_entry(doc["entry"], doc["params"], s)
                    self.assertEqual(r["batch"], doc["batch"])
                    self.assertEqual(json.loads(json.dumps(r["result"])), doc["result"])


if __name__ == "__main__":
    unittest.main()
