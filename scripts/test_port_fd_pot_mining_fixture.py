"""Synthetic-only receipt checks for the opt-in pot mining GUI fixture."""
import unittest

import check_fd_pot_mining_receipt as checker


def make_report(source):
    rows, tick, count_index = [], 1000, 0
    for line, step in checker.steps_from(source):
        result, artifacts = None, []
        if step.startswith("expect FD_POT_"):
            result = {"line": "[Server] " + step[7:-1]}
        elif step.startswith("expect ^Found 1"):
            result = {"line": "Found 1 matching item(s) on player TestClient"}
        elif step.startswith("expect ^No items"):
            result = {"line": "No items were found on player TestClient"}
        elif step.startswith("client assert_result "):
            result = checker.args(step)["equals"]
        elif step.startswith("client assert_sound "):
            tick += 100
            result = {"count": 1, "tick": tick}
        elif step.startswith("client assert_model "):
            a = checker.args(step)
            result = {"block": "minecraft:tripwire", "missing": False, "quads": 4}
            if "expected" in a:
                result.update(models=[a["expected"]], terrain_visible=True,
                              terrain_quads=4, has_collision=True)
        elif " assert_break_stage " in " " + step:
            a = checker.args(step)
            result = {"stage": a.get("max_stage", a["stage"])}
        elif step.startswith("client screenshot "):
            name = checker.args(step)["name"]
            result = {"path": f"screenshots/{name}.png", "width": 1280,
                      "height": 720, "hide_hud": True}
            artifacts = [f"client/screenshots/{name}.png"]
        elif step == "cmd clear TestClient farmersdelight:cooking_pot 0":
            result = {"output": ["Found 1 matching item(s) on player TestClient" if not count_index % 2
                                 else "No items were found on player TestClient"]}
            count_index += 1
        rows.append({"line": line, "step": step, "status": "PASS", "detail": None,
                     "result": result, "artifacts": artifacts})
    return {"status": "PASS", "error": None, "steps": rows}


class PotMiningReceipts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = checker.SCENARIO.read_text(encoding="utf-8")

    def setUp(self):
        self.report = make_report(self.source)

    def rows(self, part):
        return [r for r in self.report["steps"] if part in r["step"]]

    def refuses(self, source=None):
        with self.assertRaises(ValueError):
            checker.verify(self.report, source or self.source)

    def test_fresh_scoped_positive_shape(self):
        result = checker.verify(self.report, self.source)
        self.assertEqual([5,20,5,20,5], [s["attack_ticks"] for s in result["sound_events"]])
        self.assertEqual([-1,4,8,-1,-1], result["break_stages"]["3,150,6"])
        self.assertEqual([-1,4,8,-1,-1], result["break_stages"]["8,150,6"])
        self.assertEqual([1,0,1,0,1,0], result["paid_pots"])

    def test_sound_reused_session_window_or_absent_start(self):
        self.rows("client assert_sound")[2]["result"]["tick"] = self.rows("client assert_sound")[0]["result"]["tick"]
        self.refuses()
        self.report = make_report(self.source)
        self.rows("client assert_sound")[0]["result"]["count"] = 0
        self.refuses()
        changed = self.source.replace('"id":"minecraft:block.lantern.hit",',
                                      '"id":"minecraft:block.lantern.hit","since_tick":0,', 1)
        self.report = make_report(changed)
        self.refuses(changed)

    def test_actual_overlay_and_carrier_identity(self):
        for key, value in (("missing", True), ("has_collision", False),
                           ("terrain_visible", False), ("models", ["minecraft:block/stone"])):
            self.report = make_report(self.source)
            self.rows("client assert_model")[0]["result"][key] = value
            self.refuses()
        self.report = make_report(self.source)
        self.rows("assert_break_stage")[2]["result"]["stage"] = 1
        self.refuses()
        self.report = make_report(self.source)
        self.rows("assert_break_stage")[3]["result"]["stage"] = 3
        self.refuses()

    def test_server_command_owned_counts_wrong_state_and_missing_capture(self):
        self.rows("cmd clear TestClient farmersdelight:cooking_pot 0")[2]["result"]["output"] = [
            "Found 2 matching items on player TestClient"]
        self.refuses()
        self.report = make_report(self.source)
        self.rows("expect FD_POT_WET_BROKEN")[0]["result"]["line"] = "other receipt"
        self.refuses()
        self.report = make_report(self.source)
        self.rows("client screenshot")[0]["artifacts"] = []
        self.refuses()

    def test_exact_row_order_and_single_tick_string_control(self):
        self.report["steps"][4]["status"] = "BLOCKED"
        self.refuses()
        self.report = make_report(self.source)
        self.report["steps"][10:12] = self.report["steps"][10:12][::-1]
        self.refuses()
        changed = self.source.replace('client-step 4 attack {"ticks":1}', 'client-step 4 attack {"ticks":2}')
        self.report = make_report(changed)
        self.refuses(changed)


if __name__ == "__main__":
    unittest.main()
