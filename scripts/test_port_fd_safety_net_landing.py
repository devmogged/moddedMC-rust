"""Synthetic negatives for the opt-in raw Safety Net receipt checker (no game)."""

import copy
import json
import re
import unittest

import check_fd_safety_net_landing as checker


def make_trace(drop, first_tick):
    _, prep, x, floor, sneak, minimum, _ = drop
    rows = []

    def add(px, y, v, grounded, crouching=sneak):
        rows.append({
            "tick": first_tick + len(rows), "x": px, "feet_y": y, "z": 0.5,
            "velocity_y": v, "grounded": grounded, "sneak_held": sneak,
            "sneaking": sneak, "crouching": crouching,
        })

    add(prep, 151, 0, True)
    add(prep, 151, 0, True)
    start = len(rows)
    for h in (6, 5.9, 5.3, 4.4, 3.2, 1.7, 0.4):
        # Raw crouch pose can differ from the held key during airborne samples.
        add(x, floor + h, -0.5, False, False)
    contact = len(rows)
    rebound = minimum > 0
    add(x, floor, 0.6 if rebound else 0, not rebound)
    if rebound:
        for h, v in ((0.4, 0.55), (0.8, 0.35), (0.6, -0.25), (0.2, -0.4)):
            add(x, floor + h, v, False)
    while len(rows) - contact - 1 < checker.WINDOW:
        add(x, floor, 0, True)
    return {
        "finished": True, "error": None, "crouching": sneak,
        "start_tick": rows[start]["tick"], "contact_tick": rows[contact]["tick"],
        "start_y": rows[start]["feet_y"], "contact_y": rows[contact]["feet_y"],
        "peak_rise": max(s["feet_y"] for s in rows[contact:]) - rows[contact]["feet_y"],
        "peak_upward_velocity": max(s["velocity_y"] for s in rows[contact:]),
        "ticks_after_contact": checker.WINDOW, "samples": rows,
    }


def make_report(source):
    steps, health_i, pos_i, arm_i = [], 0, 0, -1
    health = ["20f", "17f", "20f", "20f", "20f", "17f"]
    positions = ["157.5d", "157.5625d", "157.5625d"]
    last_line = None
    for line, step in checker.steps_from(source):
        result = None
        if step == "cmd data get entity TestClient Health":
            last_line = "TestClient has the following entity data: " + health[health_i]
            result = {"output": [last_line]}
            health_i += 1
        elif step == "cmd data get entity TestClient Pos[1]":
            last_line = "TestClient has the following entity data: " + positions[pos_i]
            result = {"output": [last_line]}
            pos_i += 1
        elif step.startswith("client arm_landing "):
            arm_i += 1
            result = {"armed": True}
        elif step == "client landing_trace" or step.startswith("client assert_landing "):
            result = make_trace(checker.DROPS[arm_i], 100 + 200 * arm_i)
        elif step.startswith("expect "):
            pattern = step[7:]
            if re.fullmatch(r"FD_NET_[A-Z_]+\$", pattern):
                result = {"line": "[Server] " + pattern[:-1]}
            elif last_line and re.search(pattern, last_line):
                result = {"line": last_line}
            else:
                raise AssertionError(f"Unknown synthetic fixture expectation: {pattern}")
        steps.append({"line": line, "step": step, "status": "PASS",
                      "detail": None, "result": result})
    return {"status": "PASS", "error": None, "steps": steps}


class ReceiptTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = checker.SCENARIO.read_text(encoding="utf-8")

    def setUp(self):
        self.report = make_report(self.source)

    def rows(self, prefix):
        return [r for r in self.report["steps"] if r["step"].startswith(prefix)]

    def edit_trace(self, index, change):
        trace = self.rows("client landing_trace")[index]["result"]
        change(trace)
        self.rows("client assert_landing")[index]["result"] = copy.deepcopy(trace)

    def mutate_health(self, index, new):
        self.rows("cmd data get entity TestClient Health")[index]["result"]["output"] = [
            "TestClient has the following entity data: " + new
        ]

    def refuses(self):
        with self.assertRaises(ValueError):
            checker.verify(self.report, self.source)

    def test_all_three_discriminating_synthetic_receipts(self):
        result = checker.verify(self.report, self.source)["drops"]
        self.assertEqual(["17", "20", "17"], [x["health_after"] for x in result])
        self.assertEqual([False, False, True], [x["contact"]["crouching"] for x in result])
        self.assertEqual([True, False, True], [x["contact"]["grounded"] for x in result])
        self.assertEqual([6, 6, 6], [x["raw_drop_height"] for x in result])
        self.assertGreater(result[1]["peak_upward_velocity"], 0)

    def test_status_order_and_exact_scenario_binding(self):
        for change in (
            lambda r: r.update(status="BLOCKED"),
            lambda r: r["steps"].pop(),
            lambda r: r["steps"][3].update(status="NOT_RUN"),
            lambda r: r["steps"][3].update(step="cmd say different"),
            lambda r: r["steps"].__setitem__(slice(3, 5), r["steps"][3:5][::-1]),
        ):
            with self.subTest(change=change):
                self.report = make_report(self.source)
                change(self.report)
                self.refuses()
        self.report = make_report(self.source)
        self.rows("expect FD_NET_GEOMETRY")[0]["result"] = {"line": "not the geometry marker"}
        self.refuses()

    def test_independent_exact_health_and_server_height(self):
        for index, new in ((0, "19f"), (1, "20f"), (1, "0f"),
                           (3, "19f"), (4, "19.9f"), (5, "17.01f"), (5, "20f")):
            with self.subTest(index=index, new=new):
                self.report = make_report(self.source)
                self.mutate_health(index, new)
                self.refuses()
        self.report = make_report(self.source)
        self.rows("cmd data get entity TestClient Health")[0]["result"]["output"] *= 2
        self.refuses()
        self.report = make_report(self.source)
        self.rows("cmd data get entity TestClient Pos[1]")[2]["result"]["output"] = [
            "TestClient has the following entity data: 157.5d"
        ]
        self.refuses()

    def test_raw_trace_not_replaced_with_summary_or_other_drop(self):
        self.rows("client assert_landing")[0]["result"] = self.rows("client landing_trace")[2]["result"]
        self.refuses()
        self.report = make_report(self.source)
        self.edit_trace(1, lambda t: t.pop("samples"))
        self.refuses()
        self.report = make_report(self.source)
        self.edit_trace(1, lambda t: t.update(peak_rise=t["peak_rise"] + 0.5))
        self.refuses()

    def test_contact_key_pose_and_previous_grounded_pad_are_separate(self):
        for field in ("sneak_held", "sneaking", "crouching"):
            self.report = make_report(self.source)
            def change(t):
                idx = t["contact_tick"] - t["samples"][0]["tick"]
                t["samples"][idx][field] = False
            self.edit_trace(2, change)
            self.refuses()
        self.report = make_report(self.source)
        self.edit_trace(2, lambda t: t["samples"][1].update(crouching=False))
        self.refuses()
        self.report = make_report(self.source)
        self.edit_trace(2, lambda t: t["samples"][-1].update(sneak_held=False))
        self.refuses()
        self.report = make_report(self.source)
        self.edit_trace(0, lambda t: [s.update(grounded=False) for s in t["samples"]])
        self.refuses()

    def test_tick_motion_raw_start_and_upward_velocity_are_not_fabricated(self):
        for change in (
            lambda t: t["samples"][4].update(tick=t["samples"][3]["tick"]),
            lambda t: t["samples"][4].update(velocity_y=float("nan")),
            lambda t: t["samples"][4].update(x=200),
            lambda t: t["samples"][2].update(grounded=True),
            lambda t: t["samples"][2].update(feet_y=t["start_y"] - 0.3),
            lambda t: t["samples"].pop(),
        ):
            with self.subTest(change=change):
                self.report = make_report(self.source)
                self.edit_trace(1, change)
                self.refuses()
        self.report = make_report(self.source)
        def zero_velocity(t):
            for s in t["samples"]:
                s["velocity_y"] = min(s["velocity_y"], 0)
            t["peak_upward_velocity"] = 0
        self.edit_trace(1, zero_velocity)
        self.refuses()
        self.report = make_report(self.source)
        def upward_control(t):
            t["samples"][-1]["velocity_y"] = 0.2
            t["peak_upward_velocity"] = 0.2
        self.edit_trace(0, upward_control)
        self.refuses()

    def test_json_duplicate_and_nonfinite_are_refused(self):
        with self.assertRaises(ValueError):
            json.loads('{"status":"FAIL","status":"PASS"}', object_pairs_hook=checker.unique_object)
        with self.assertRaises(ValueError):
            json.loads('{"velocity_y":NaN}', parse_constant=checker.invalid_constant)


if __name__ == "__main__":
    unittest.main()
