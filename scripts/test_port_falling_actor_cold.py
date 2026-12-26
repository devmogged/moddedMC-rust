"""Synthetic #2146 transcript admission controls. No world, actor or game is launched."""
import hashlib
import re
import unittest

import check_falling_actor_cold as check


SHA = "a" * 64
LOAD = "18:20:00 INFO moddedmc: loaded abi_properties 0.1.0 from mods/abi_properties.mmc"
SUMMARY = "18:20:00 INFO moddedmc: loaded 1 mods in 1s"
HASH = "[mods] SHA256 " + SHA.upper() + " abi_properties.mmc"
READY = "18:20:01 INFO Started server; took synthetic"
STOP = "[scenario] normal-stop exit-code=0"
UID = {0: "[I; -123, 456, 789, 1]", 1: "[I; 12, -34, 56, 78]"}
POS = {0: "[1028.5d, 299.6d, 1028.5d]", 1: "[1035.5d, 299.61d, 1028.5d]"}
MARKERS = ("FALL2146_LOADED", "FALL2146_READY", "FALL2146_PAID", "FALL2146_QUEUED",
           "FALL2146_DELAY", "FALL2146_IN_FLIGHT", "FALL2146_COLD_FLIGHT", "FALL2146_LANDED")


def receipts(scene):
    console, raw = [], []
    tick = 1234
    starts = 0
    for step in [s.strip() for s in scene.splitlines() if s.strip() and not s.lstrip().startswith("#")]:
        console.append("> " + step)
        response = None
        if step == "start frozen":
            starts += 1
            console.extend([HASH, "ok: " + SUMMARY])
            raw.extend([HASH, f"[scenario] packaged-assets-only=1 boot={starts}", LOAD, SUMMARY, READY])
        elif step == "stop":
            raw.append(STOP)
        elif step.startswith("cmd tick sprint "):
            tick += int(step.split()[-1][:-1])
        elif step.startswith("await-cmd "):
            _, query = step.split(" && ", 1)
            if query == "execute in minecraft:overworld run seed":
                response = "Seed: [2146]"
            elif query == "execute in minecraft:overworld run time query gametime":
                response = f"The game time is {tick} tick(s)"
            elif " run say FALL2146_" in query:
                response = "[Server] " + query.rsplit(" ", 1)[-1]
            elif query == "clear falling2146 abi_properties:falling 0":
                response = "Found 1 matching item"
            elif query.startswith("execute if entity @e[type=minecraft:falling_block,"):
                response = "Test passed, count: " + ("2" if "distance=..60]" in query else "1")
            elif query.startswith("data get entity @e[type=minecraft:falling_block,"):
                stage = int(re.search(r'Properties:\{stage:"([01])"\}', query)[1])
                field = query.rsplit(" ", 1)[-1]
                value = {"UUID": UID[stage], "Pos": POS[stage], "Time": "4"}[field]
                response = "Falling Block has the following entity data: " + value
            else:
                raise AssertionError("unmodeled query " + query)
        elif step.startswith("await "):
            if "joined as" in step:
                response = "[bot] joined as falling2146 at Vector3 { x: 0.5, y: 80.0, z: 0.5 }"
            elif "did: physics manual" in step:
                response = "[bot] did: physics manual"
            elif "did: hotbar 0" in step:
                response = "[bot] did: hotbar 0"
            elif "did: use" in step:
                response = "[bot] did: use 1029 300 1028 west main 0 0.5 0.5"
            elif "commands\\.tick\\.sprint\\.report" in step:
                response = "[bot] chat: commands.tick.sprint.report"
            elif "left the game" in step:
                response = "falling2146 left the game"
            else:
                raise AssertionError("unmodeled await " + step)
        elif step.startswith("reject-log "):
            console.append("ok: none")
        if response is not None:
            console.append("ok: " + response)
            raw.append(response)
    raw = "\n".join(raw).encode()
    console.extend([receipt_line(raw), "all checks passed; log: owned/scenario.log"])
    return "\n".join(console), raw


def receipt_line(raw):
    return ("[scenario] packaged-assets-only: 2 complete normal boots, "
            "0 local asset JAR admission/failure lines, log SHA256=" + hashlib.sha256(raw).hexdigest().upper())


def linked_cold(console, raw, old, new):
    warm_console, cold_console = console.rsplit("> start frozen", 1)
    warm_raw, cold_raw = raw.rsplit(b"[scenario] packaged-assets-only=1 boot=2", 1)
    assert old in cold_console and old.encode() in cold_raw, old
    changed_raw = warm_raw + b"[scenario] packaged-assets-only=1 boot=2" + cold_raw.replace(old.encode(), new.encode(), 1)
    changed_console = warm_console + "> start frozen" + cold_console.replace(old, new, 1)
    changed_console = changed_console.replace(receipt_line(raw), receipt_line(changed_raw))
    return changed_console, changed_raw


class FallingActorColdReceipts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scene = check.SCENE.read_text(encoding="utf-8")
        cls.console, cls.raw = receipts(cls.scene)

    def test_full_exact_two_stage_paid_and_cold_shape(self):
        result = check.verify(self.scene, self.console, self.raw, SHA)
        self.assertEqual(result["ticks"], [0, 1, 5, 0, 120])
        self.assertEqual(result["boots"], 2)
        self.assertEqual([a["uuid"] for a in result["actors"]], [(-123, 456, 789, 1), (12, -34, 56, 78)])
        self.assertEqual([a["pos"][0] for a in result["actors"]], ["1028.5", "1035.5"])
        self.assertEqual([a["time"] for a in result["actors"]], [4, 4])
        self.assertEqual(result["package_sha256"], SHA)
        self.assertEqual(result["log_sha256"], hashlib.sha256(self.raw).hexdigest())

    def assert_linked_cold_refused(self, old, new):
        console, raw = linked_cold(self.console, self.raw, old, new)
        with self.assertRaises(ValueError):
            check.verify(self.scene, console, raw, SHA)

    def test_cold_replacement_actor_or_state_time_reset_refused(self):
        for old, new in [(UID[0], "[I; -123, 456, 789, 2]"),
                         (UID[1], UID[0]), (UID[0], "[I; 0, 0, 0, 0]"),
                         (UID[0], "[I; -2147483649, 456, 789, 1]"),
                         (POS[0], "[1028.5d, 299.5d, 1028.5d]"),
                         (POS[1], "[1028.5d, 299.61d, 1028.5d]"),
                         ("following entity data: 4", "following entity data: 0"),
                         ("following entity data: 4", "following entity data: 5"),
                         ("Test passed, count: 2", "Test passed, count: 1"),
                         ("Found 1 matching item", "Found 2 matching items")]:
            with self.subTest(change=(old, new)):
                self.assert_linked_cold_refused(old, new)

    def test_cold_actor_queries_and_complete_log_required(self):
        # Same stage and UUID earlier in the warm log do not satisfy cold.
        before, cold = self.raw.rsplit(b"[scenario] packaged-assets-only=1 boot=2", 1)
        bad = before + b"[scenario] packaged-assets-only=1 boot=2" + cold.replace(UID[0].encode(), b"[unbound]", 1)
        with self.assertRaises(ValueError):
            check.verify(self.scene, self.console.replace(receipt_line(self.raw), receipt_line(bad)), bad, SHA)
        for transcript in (self.console.replace("> start frozen", "> start", 1),
                           self.console.replace("> cmd setblock 1035 300 1028 abi_properties:falling[stage=1]\n", "", 1),
                           self.console.replace("ok: [Server] FALL2146_COLD_FLIGHT\n", "", 1),
                           self.console.replace("ok: [Server] FALL2146_LANDED\n", "", 1)):
            with self.subTest(transcript=transcript[-100:]), self.assertRaises(ValueError):
                check.verify(self.scene, transcript, self.raw, SHA)

    def test_clock_gaps_are_not_frozen_cold_or_exact_delay(self):
        self.assert_linked_cold_refused("The game time is 1240 tick(s)", "The game time is 1241 tick(s)")
        # Both linked cold clock observations shifted together still fail continuity.
        console, raw = self.console, self.raw
        old = "The game time is 1240 tick(s)"
        for _ in range(2):
            console, raw = linked_cold(console, raw, old, "The game time is 1241 tick(s)")
        with self.assertRaises(ValueError):
            check.verify(self.scene, console, raw, SHA)
        # A first-boot one-tick delay falsely reporting two must be rejected.
        old = "The game time is 1235 tick(s)"
        new = "The game time is 1236 tick(s)"
        raw = self.raw.replace(old.encode(), new.encode(), 1)
        console = self.console.replace(old, new, 1).replace(receipt_line(self.raw), receipt_line(raw))
        with self.assertRaises(ValueError):
            check.verify(self.scene, console, raw, SHA)

    def test_exact_package_admission_and_final_stop(self):
        for raw in (
            self.raw.replace(HASH.encode(), HASH.replace(SHA.upper(), "B" * 64).encode(), 1),
            self.raw.replace(LOAD.encode(), LOAD.replace("abi_properties ", "foreign ").encode(), 1),
            self.raw.replace(HASH.encode(), (HASH + "\n" + HASH).encode(), 1),
            self.raw.replace(b"loaded 1 mods", b"loaded 2 mods", 1),
            self.raw.replace(b"[scenario] packaged-assets-only=1 boot=2\n", b"", 1),
            self.raw.replace(STOP.encode(), b"[scenario] normal-stop exit-code=1", 1),
            self.raw + b"\nWARN moddedmc: using local unowned.jar",
        ):
            with self.subTest(raw=raw[:120]), self.assertRaises(ValueError):
                check.verify(self.scene, self.console.replace(receipt_line(self.raw), receipt_line(raw)), raw, SHA)
        with self.assertRaises(ValueError):
            check.verify(self.scene, self.console.replace(receipt_line(self.raw), "[unbound final receipt]"), self.raw, SHA)

    def test_authored_scene_only_real_placement_and_frozen_native_identity(self):
        lines = check.steps(self.scene)
        split = lines.index("stop")
        self.assertEqual([s for s in lines if s.startswith("bot use ")], ["bot use 1029 300 1028 west main 0 0.5 0.5"])
        self.assertNotIn("cmd setblock 1028 300 1028 abi_properties:falling[stage=0]", lines)
        self.assertEqual([s for s in lines if s.startswith("cmd tick sprint ")],
                         ["cmd tick sprint 1t", "cmd tick sprint 5t", "cmd tick sprint 120t"])
        self.assertFalse(any(s.startswith(("cmd summon ", "cmd data ", "cmd setblock ", "cmd item ", "bot use "))
                             for s in lines[split + 1:]))
        for marker in MARKERS:
            self.assertEqual(sum(s.endswith(" run say " + marker) for s in lines), 1)


if __name__ == "__main__":
    unittest.main()
