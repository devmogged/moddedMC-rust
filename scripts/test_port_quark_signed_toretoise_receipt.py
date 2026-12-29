"""Synthetic-only controls for the raw signed Toretoise receipt checker."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-signed-toretoise-cooldown"
SCENARIO = ROOT / "tests/scenarios/quark-signed-toretoise-cooldown.txt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_run = CHECKER["verify_run"]
parse_state = CHECKER["parse_state"]

UUID = "[I; 123, -456, 789, -1011]"
STATES = {
    "SPAWN": (False, 2, 0),
    "HARVEST_ONE": (False, 0, 0),
    "TAMED": (True, 0, 0),
    "REGROWN": (True, 5, -7),
    "COLD": (True, 5, -7),
    "HARVEST_TWO": (True, 0, -7),
    "REFUSED_REGROWTH": (True, 0, -7),
    "AFTER_TICKS": (True, 0, -7),
}


def byte_array(text):
    return "[B; " + ", ".join(f"{byte}b" for byte in text.encode("ascii")) + "]"


def state_array(tamed, ore, cooldown):
    return byte_array(json.dumps(
        {"tamed": tamed, "oreType": ore, "eatCooldown": cooldown, "angeryTicks": 0},
        separators=(",", ":"),
    ))


def synthetic_log(overrides=None, cold_uuid=UUID):
    states = {**STATES, **(overrides or {})}
    sha = "A" * 64
    lines = [
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
    ]
    for stage, state in states.items():
        if stage == "COLD":
            lines += [
                "Saved the game",
                "[scenario] normal-stop exit-code=0",
                f"[mods] SHA256 {sha} quark.mmc",
                "[scenario] packaged-assets-only=1 boot=2",
                "12:02:00 INFO Started server; took 2s",
            ]
        if stage == "AFTER_TICKS":
            lines += [
                "Completed overworld game time 431: 241 tick(s)",
                "Completed overworld game time 432: 361 tick(s)",
            ]
        lines += [
            f"[Server] ST_{stage}_BEGIN",
            f"Toretoise has the following entity data: {cold_uuid if stage == 'COLD' else UUID}",
            f"Toretoise has the following entity data: {state_array(*state)}",
        ]
        if stage in ("HARVEST_ONE", "HARVEST_TWO"):
            ore = "iron" if stage == "HARVEST_ONE" else "copper"
            lines += [
                f'Item has the following entity data: "minecraft:deepslate_{ore}_ore"',
                "Item has the following entity data: 1",
            ]
        lines.append(f"[Server] ST_{stage}_END")
    lines.append("[scenario] normal-stop exit-code=0")
    return "\n".join(lines)


class SignedToretoiseReceipt(unittest.TestCase):

    def test_registered_trapped_chest_is_not_a_runtime_trap(self):
        normal = "12:20:46  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        failures = (
            "runtime trapped",
            "trapped before " + normal,
            normal + " trapped after",
            normal.replace("INFO", "ERROR"),
            "ERROR copied " + normal,
            normal.replace("INFO", "info"),
            " " + normal,
            normal + " extra",
            normal.replace("quark:", "other:"),
            normal.replace("_chest ", "_chestplate "),
            normal.replace("24 states", "23 states"),
            "native code panicked",
            "quark failed to register",
            "[bot] error",
        )
        checker = CHECKER["FORBIDDEN"]
        for path in (
            "tests/scenarios/quark-signed-toretoise-cooldown.txt",
        ):
            lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
            guards = [line[len("reject-log (?i)"):] for line in lines
                      if line.startswith("reject-log (?i)") and "panicked" in line]
            self.assertEqual(guards, [checker.pattern], path)
        self.assertIsNone(checker.search(normal))
        for failure in failures:
            with self.subTest(failure=failure):
                self.assertIsNotNone(checker.search(failure))

    def test_native_stops_and_known_storage_errors(self):
        raw = synthetic_log()
        stop = "[scenario] normal-stop exit-code=0"
        for bad in (raw.replace(stop, ""), raw + "\n" + stop, raw.replace(stop, stop + " ", 1),
                    raw.replace(stop, "[scenario] normal-stop exit-code=1", 1),
                    raw.replace("Saved the game\n" + stop, stop + "\nSaved the game"),
                    raw.replace("[Server] ST_AFTER_TICKS_END\n" + stop,
                                stop + "\n[Server] ST_AFTER_TICKS_END")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)
        storage = (
            "Failed to save",
            "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:",
            "Failed flushing due regions:", "Failed syncing idle regions:",
            "Failed writing Chunk to disk ", "Failed writing region file:",
        )
        self.assertEqual(set(CHECKER["NATIVE_STOP_FAILURES"]), set(storage))
        paired = "\n".join("[Not Secure] " + line + "\n" + line if line.startswith("[Server] ST_")
                           else line for line in raw.splitlines())
        self.assertEqual(verify(paired)["completedTicks"], 120)
        final = "[Server] ST_AFTER_TICKS_END"
        for bad in (paired.replace("\n" + final, "", 1),
                    paired.replace("\n" + final, "\n" + final + "\n" + final, 1),
                    paired.replace("\n" + final + "\n" + stop, "\n" + stop + "\n" + final)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)
        for msg in storage:
            for bad in (raw.replace(stop, msg + "\n" + stop, 1), raw + "\n" + msg):
                with self.subTest(msg=msg), self.assertRaisesRegex(ValueError, "storage"):
                    verify(bad)
        for msg in ("Failed to flush packet for client 1: closed", "Failed to flush packets for client 1: closed"):
            self.assertEqual(verify(raw + "\n" + msg)["completedTicks"], 120)
        normal = "12:20:46  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        self.assertEqual(verify(raw + "\n" + normal)["completedTicks"], 120)
        for bad in ("ERROR copied " + normal, " " + normal, normal.replace("INFO", "info")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(raw + "\n" + bad)

    def test_complete_signed_sequence_same_cold_uuid_and_owned_ore(self):
        result = verify(synthetic_log())
        self.assertEqual(result["uuid"], (123, -456, 789, -1011))
        self.assertEqual(result["cooldownTicks"], -7)
        self.assertEqual(result["oreType"], 0)
        self.assertEqual(result["completedTicks"], 120)
        self.assertEqual(result["observedDrops"], {
            "HARVEST_ONE": ("iron", 1), "HARVEST_TWO": ("copper", 1),
        })

    def test_refuses_clamped_or_changed_state_and_wrong_harvests(self):
        log = synthetic_log()
        examples = [
            synthetic_log({"REGROWN": (True, 5, 0)}),
            synthetic_log({"COLD": (True, 4, -7)}),
            synthetic_log({"HARVEST_TWO": (True, 0, 0)}),
            synthetic_log({"REFUSED_REGROWTH": (True, 3, -7)}),
            synthetic_log({"AFTER_TICKS": (True, 0, -6)}),
            synthetic_log(cold_uuid="[I; 124, -456, 789, -1011]"),
            log.replace("deepslate_copper_ore", "deepslate_lapis_ore"),
            log.replace("Item has the following entity data: 1",
                        "Item has the following entity data: 0", 1),
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_refuses_folded_malformed_duplicate_or_out_of_range_raw_state(self):
        valid = state_array(True, 2, -7)
        for raw in (
            valid[:-1] + ", <...>]",
            valid.replace("123b", "128b", 1),
            byte_array('{"tamed":true,"oreType":2,"eatCooldown":-7,"eatCooldown":0,"angeryTicks":0}'),
            byte_array('{"tamed":1,"oreType":2,"eatCooldown":-7,"angeryTicks":0}'),
            state_array(True, 6, -7),
            state_array(True, 2, 2**31),
        ):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                parse_state(raw)

    def test_requires_boot_order_paid_markers_save_fence_and_exact_replies(self):
        log = synthetic_log()
        state_line = f"Toretoise has the following entity data: {state_array(False, 2, 0)}"
        for bad in (
            log.replace("boot=2", "boot=1"),
            log.replace("Saved the game\n", ""),
            log.replace("ST_TAMED_BEGIN", "ST_SPAWN_BEGIN"),
            log.replace("ST_REFUSED_REGROWTH_END\n", ""),
            log.replace("432: 361", "432: 360"),
            log.replace("Completed overworld game time 431: 241 tick(s)\n", ""),
            log.replace(state_line, state_line + "\n" + state_line, 1),
            log.replace(state_line + "\n", "", 1),
            log + "\n[bot] error: fixture did not finish",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_exact_retained_config_and_actual_source_controls(self):
        expected = (FIXTURE / "config.json").read_bytes()
        self.assertEqual(json.loads(expected), {
            "enabled": True, "regrowChance": 1, "cooldownTicks": -7,
            "foods": ["minecraft:glow_berries", "minecraft:carrot"],
        })
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            config = run / "config/quark/toretoises.json"
            config.parent.mkdir(parents=True)
            config.write_bytes(expected)
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run)["cooldownTicks"], -7)
            config.write_bytes(expected.replace(b"-7", b"0"))
            with self.assertRaisesRegex(ValueError, "configuration"):
                verify_run(run)

        lines = SCENARIO.read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines.count("start"), 2)
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(lines.count("bot attack minecraft:turtle 132.5 150 132.5"), 2)
        self.assertEqual(lines.count("bot use-entity turtle 132.5 150 132.5 off"), 3)
        self.assertEqual(sum(line.startswith("cmd item replace entity tester weapon.offhand")
                             for line in lines), 1)
        self.assertEqual(sum(line.endswith(" data.moddedmc.state") for line in lines), 8)
        self.assertIn("cmd tick step 120t", lines)
        self.assertTrue(any(line.endswith("&& tick query completed 431") for line in lines))
        self.assertTrue(any(line.endswith("&& tick query completed 432") for line in lines))
        self.assertNotIn("cmd summon", "\n".join(lines))
        self.assertFalse(any("cmd data merge entity" in line and "moddedmc" in line for line in lines))
        for name, count in (
            ("SPAWN", 4), ("HARVEST_ONE", 4), ("TAMED", 3), ("REGROWN", 2),
            ("COLD", 2), ("HARVEST_TWO", 2), ("REFUSED_REGROWTH", 1), ("AFTER_TICKS", 1),
        ):
            marker_line = next(line for line in lines if line.endswith(f"run say ST_{name}_BEGIN"))
            self.assertIn(f"count:{count}", marker_line)
            self.assertIn("SignedCooldown:73", marker_line)


if __name__ == "__main__":
    unittest.main()
