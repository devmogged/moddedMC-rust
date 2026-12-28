"""Pure authored-fixture and synthetic parser controls, not live game evidence."""

import hashlib
import json
import re
import unittest

from saints_ivy_order_receipt import (
    ACTOR, FIXTURE, NATIVE_STOP_FAILURES, expected_steps, offline_player_uuid, verify,
)

PACKAGE_SHA = "12" * 32
PLAYER = offline_player_uuid()


def synthetic_reply(step, previous, arm):
    """Only synthetic parser data; never a real scenario receipt."""
    if " run say " in step:
        return "[server] " + step.rsplit(" run say ", 1)[1]
    if step.endswith(" UUID"):
        values = PLAYER if step.endswith(" ivy_order UUID") else ACTOR
        return "Ivy has the following entity data: [I; " + ", ".join(map(str, values)) + "]"
    if "Offers.Recipes[" in step and step.endswith(".sell.id"):
        index = int(re.search(r"Recipes\[(\d)\]", step)[1])
        ids = ["minecraft:stick", "minecraft:iron_nugget"]
        if arm == "baseline":
            ids.reverse()
        return f'Ivy has the following entity data: "{ids[index]}"'
    if step.endswith("clear ivy_order minecraft:paper 0"):
        return "Found 2 matching items on player ivy_order"
    if step.endswith("clear ivy_order minecraft:stick 0"):
        return "Found 3 matching items on player ivy_order"
    if "Test passed[.,]" in step:
        return "Test passed, count: 1"
    if "Successfully filled" in step:
        return "Successfully filled 225 blocks"
    if "joined as ivy_order" in step:
        return "[bot] joined as ivy_order"
    if "teleported to" in step:
        return "[bot] teleported to Vector3 { x: 1026.5, y: 224.0, z: 1027.5 }"
    if "dialog:" in step:
        return "[bot] dialog: synthetic action saintsdragons:ivy/10/" + step[-1]
    if "did: " in step and previous.startswith("bot "):
        return "[bot] did: " + previous[4:]
    raise AssertionError(f"unmodeled synthetic expectation: {step}")


def synthetic_arm(arm):
    transcript = []
    raw = []
    boot = 0
    previous = ""
    for step in expected_steps(arm):
        transcript.append("> " + step)
        if step == "start":
            boot += 1
            raw += [
                f"[mods] SHA256 {PACKAGE_SHA.upper()} saints-dragons.mmc",
                f"[scenario] packaged-assets-only=1 boot={boot}",
            ]
        elif step == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif step.startswith(("await ", "await-cmd ")):
            reply = synthetic_reply(step, previous, arm)
            raw.append(reply)
            transcript.append("  ok: " + reply)
        elif step.startswith("reject-log "):
            transcript.append("  ok: none")
        previous = step
    log = ("\n".join(raw) + "\n").encode()
    transcript += [
        "[scenario] packaged-assets-only: 2 complete normal boots, "
        "0 local asset JAR admission/failure lines, log SHA256=" + hashlib.sha256(log).hexdigest(),
        "all checks passed; log: owned/synthetic/scenario.log",
    ]
    return "\n".join(transcript), log


def bind_log(transcript, old, changed):
    return transcript.replace(hashlib.sha256(old).hexdigest(), hashlib.sha256(changed).hexdigest())


class IvyOrderFixture(unittest.TestCase):
    def test_exact_datapack_and_arms_only_differ_in_expected_order(self):
        data = FIXTURE / "datapack"
        meta = json.loads((data / "pack.mcmeta").read_text())["pack"]
        self.assertEqual(meta["min_format"], [129, 0])
        self.assertEqual(meta["max_format"], [129, 0])
        paths = sorted(path.relative_to(data).as_posix() for path in data.rglob("*") if path.is_file())
        self.assertEqual(paths, ["data/qa/ivy_trades/a-.json", "data/qa/ivy_trades/a.json", "pack.mcmeta"])
        for path, buy, buy_count, sell, sell_count in (
            ("a.json", "minecraft:paper", 2, "minecraft:stick", 3),
            ("a-.json", "minecraft:copper_ingot", 1, "minecraft:iron_nugget", 4),
        ):
            actual = json.loads((data / "data/qa/ivy_trades" / path).read_text())
            self.assertEqual(actual, {"trades": [{
                "cost_a": {"item": buy, "count": buy_count},
                "result": {"item": sell, "count": sell_count},
                "max_uses": 5, "xp": 0, "price_multiplier": 0,
            }]})
        baseline, candidate = map(expected_steps, ("baseline", "candidate"))
        self.assertEqual(len(baseline), len(candidate))
        changes = [(old, new) for old, new in zip(baseline, candidate) if old != new]
        self.assertEqual(len(changes), 18)
        for old, new in changes:
            self.assertTrue("Offers.Recipes[0].sell" in old or "Offers.Recipes[1].sell" in old)
            swapped = (old.replace('minecraft:stick', '_temporary_stick')
                       .replace('minecraft:iron_nugget', 'minecraft:stick')
                       .replace('_temporary_stick', 'minecraft:iron_nugget')
                       .replace('count:3', '_temporary_count')
                       .replace('count:4', 'count:3').replace('_temporary_count', 'count:4'))
            self.assertEqual(swapped, new)
        for steps in (baseline, candidate):
            self.assertEqual([step for step in steps if step in ("start", "stop")], ["start", "stop"] * 2)
            self.assertEqual(steps.count("botstart ivy_order"), 2)
            self.assertEqual(sum(step.startswith("cmd summon ") for step in steps), 1)
            last_start = len(steps) - 1 - steps[::-1].index("start")
            self.assertFalse(any(step.startswith(("cmd summon ", "cmd item replace ", "bot inventory-click",
                                                  "bot use-entity", "cmd clear "))
                                 for step in steps[last_start:]))
            markers = [step.rsplit(" run say ", 1)[1] for step in steps if " run say " in step]
            self.assertEqual(len(markers), len(set(markers)))
            self.assertTrue(all(len(marker) < 32 for marker in markers))
            for i, step in enumerate(steps):
                if step == "stop":
                    self.assertTrue(steps[i + 1].startswith("reject-log "))
                    self.assertTrue(all(marker in steps[i + 1] for marker in NATIVE_STOP_FAILURES))
            self.assertEqual(steps.count("await-cmd 15 ^Found 2 matching item && clear ivy_order minecraft:paper 0"), 1)
            self.assertEqual(steps.count("await-cmd 15 ^Found 3 matching item && clear ivy_order minecraft:stick 0"), 2)
            self.assertIn("bot expect inventory-within 15 slot 2 minecraft:stick 3", steps)
            self.assertIn("bot expect inventory-within 15 slot 32 minecraft:stick 3", steps)
            self.assertTrue(any("IVY_COLD_A_1$" in step and "uses:1" in step for step in steps))
            self.assertTrue(any("IVY_COLD_B_0$" in step and "uses:0" in step for step in steps))

    def test_synthetic_complete_arms_are_distinct(self):
        self.assertNotEqual(ACTOR, PLAYER)
        for arm in ("baseline", "candidate"):
            transcript, log = synthetic_arm(arm)
            self.assertEqual(verify(arm, transcript, log, PACKAGE_SHA, 0), PLAYER)
            with self.assertRaises(ValueError):
                verify("candidate" if arm == "baseline" else "baseline", transcript, log, PACKAGE_SHA, 0)
            with self.assertRaises(ValueError):
                verify(arm, transcript, log, PACKAGE_SHA, 1)

    def test_synthetic_missing_stop_wrong_package_and_late_native_failure(self):
        transcript, log = synthetic_arm("candidate")
        lines = log.splitlines(keepends=True)
        stop = b"[scenario] normal-stop exit-code=0\n"
        package = f"[mods] SHA256 {PACKAGE_SHA.upper()} saints-dragons.mmc\n".encode()
        changed_logs = [
            b"".join(lines[:-1]),  # missing final normal stop
            b"".join(lines[:-1] + [b"[scenario] normal-stop exit-code=1\n"]),
            log.replace(package, f"[mods] SHA256 {'34' * 32} saints-dragons.mmc\n".encode(), 1),
            log + b"Failed to write region\n",  # terminal native reader failure
            log + b"Failed to save\n",
            log + b"Failed to flush\n",
            log + b"Failed to write chunk\n",
        ]
        self.assertEqual(lines[-1], stop)
        for changed in changed_logs:
            with self.subTest(changed=changed[-70:]), self.assertRaises(ValueError):
                verify("candidate", bind_log(transcript, log, changed), changed, PACKAGE_SHA, 0)

    def test_synthetic_raw_order_identity_and_missing_payment_receipt(self):
        transcript, log = synthetic_arm("candidate")
        marker = b"[server] IVY_PAID_A_1\n"
        changed = log.replace(marker, b"")
        with self.assertRaises(ValueError):
            verify("candidate", bind_log(transcript, log, changed), changed, PACKAGE_SHA, 0)
        changed = log.replace(b"Found 3 matching items on player ivy_order\n", b"", 1)
        with self.assertRaises(ValueError):
            verify("candidate", bind_log(transcript, log, changed), changed, PACKAGE_SHA, 0)
        altered = b"Ivy has the following entity data: [I; 5736, 20261228, 11, 99]"
        changed = log.replace(altered, b"Ivy has the following entity data: [I; 5736, 20261228, 11, 100]", 1)
        with self.assertRaises(ValueError):
            verify("candidate", bind_log(transcript, log, changed), changed, PACKAGE_SHA, 0)
        # Reversing the two raw result replies cannot be certified by the prior transcript.
        one = b'Ivy has the following entity data: "minecraft:stick"'
        two = b'Ivy has the following entity data: "minecraft:iron_nugget"'
        changed = log.replace(one, b"_temporary_", 1).replace(two, one, 1).replace(b"_temporary_", two, 1)
        with self.assertRaises(ValueError):
            verify("candidate", bind_log(transcript, log, changed), changed, PACKAGE_SHA, 0)


if __name__ == "__main__":
    unittest.main()
