"""Synthetic checker controls; never start a server or claim a game receipt."""

import hashlib
import re
import unittest

import saints_mossback_byte_receipt as receipt


DIGEST = "a" * 64
AGES = {
    "baseline": (0, 0, -24000, 0, 0, 0),
    "candidate": (0, 0, -24000, -24000, -24000, 0),
}
INPUTS = [
    "saintsdragons:mossback",
    "saintsdragons:mossback[minecraft:custom_data={BabyMossback:0b}]",
    "saintsdragons:mossback[minecraft:custom_data={BabyMossback:1b}]",
    "saintsdragons:mossback[minecraft:custom_data={BabyMossback:-1b}]",
    "saintsdragons:mossback[minecraft:custom_data={BabyMossback:2b}]",
    "saintsdragons:mossback[minecraft:custom_data={BabyMossback:1}]",
]


def synthetic(arm, *, clock_values=None, actors=None):
    """Make inert response text for parser tests only, not a real scenario result."""
    clock_values = clock_values or [77] * 7
    actors = actors or [(10, 20, 30, i + 1) for i in range(6) for _ in range(2)]
    actor_index = age_index = clock_index = 0
    out = []
    raw = [
        f"[mods] SHA256 {DIGEST.upper()} saints-dragons.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
    ]

    def uuid_text(words):
        return "following entity data: [I; " + ", ".join(map(str, words)) + "]"

    for step in receipt.expected_steps(arm):
        out.append(f"> {step}")
        if step == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif step.startswith("reject-log "):
            out.append("ok: none")
        elif step.startswith(("await ", "await-cmd ")):
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            if " && tick query completed " in step:
                token = 701 + clock_index
                line = f"Completed overworld game time {token}: {clock_values[clock_index]} tick(s)"
            elif step.endswith(" && time query gametime"):
                line = f"The game time is {clock_values[clock_index]} tick(s)"
                clock_index += 1
            elif step.endswith(" UUID"):
                if step.endswith(f" {receipt.PLAYER} UUID"):
                    words = receipt.offline_player_uuid()
                else:
                    words = actors[actor_index]
                    actor_index += 1
                line = uuid_text(words)
            elif step.endswith(" Age"):
                line = f"following entity data: {AGES[arm][age_index]}"
                age_index += 1
            elif step.endswith(" Inventory"):
                line = "following entity data: []"
            elif step.endswith(" SelectedItemSlot"):
                line = "following entity data: 0"
            elif step.endswith(".BabyMossback"):
                line = pattern.removesuffix("$")
            elif pattern.startswith("MB_"):
                line = "[Server] " + pattern.removesuffix("$")
            elif pattern.startswith("^Test passed"):
                count = re.search(r"count:\\s\*(\d+)\$", pattern)[1]
                line = f"Test passed, count: {count}"
            elif pattern.startswith("^Found 1 matching"):
                line = f"Found 1 matching item(s) on player {receipt.PLAYER}"
            elif pattern.startswith("Successfully filled"):
                line = "Successfully filled 1 blocks"
            elif pattern.startswith(r"\[bot\] joined as"):
                line = f"[bot] joined as {receipt.PLAYER} at (0, 0, 0)"
            elif pattern.startswith(r"\[bot\]"):
                line = pattern.replace(r"\[", "[").replace(r"\]", "]").removesuffix("$")
            elif pattern.startswith("Replaced a slot"):
                line = pattern
            else:
                raise AssertionError(f"unhandled synthetic pattern: {pattern}")
            raw.append(line)
            out.append(f"ok: {line}")
    return out, raw


def sealed(out, raw):
    log = ("\n".join(raw) + "\n").encode()
    transcript = "\n".join([
        *out,
        "[scenario] packaged-assets-only: 1 complete normal boots, "
        f"0 local asset JAR admission/failure lines, log SHA256={hashlib.sha256(log).hexdigest()}",
        "all checks passed; log: synthetic-only.log",
    ])
    return transcript, log


class MossbackByteReceipt(unittest.TestCase):
    def verify(self, arm, out, raw, digest=DIGEST, status=0):
        return receipt.verify(arm, *sealed(out, raw), digest, status)

    def test_authored_arms_only_change_two_age_expectations(self):
        baseline = receipt.expected_steps("baseline")
        candidate = receipt.expected_steps("candidate")
        self.assertEqual(len(baseline), len(candidate))
        changes = [(old, new) for old, new in zip(baseline, candidate) if old != new]
        self.assertEqual(len(changes), 4)
        for old, new in changes:
            if "_SPAWN$" in old:
                self.assertEqual(new, old.replace("Age:0,", "Age:-24000,"))
            else:
                self.assertTrue(old.endswith(" Age"))
                self.assertEqual(new, old.replace("data: 0$", "data: -24000$"))
        for arm, steps in (("baseline", baseline), ("candidate", candidate)):
            self.assertEqual(steps.count("start frozen"), 1)
            self.assertEqual(steps.count("bot use-item main"), 6)
            self.assertEqual(steps.count(f"cmd clear {receipt.PLAYER}"), 1)
            grants = [step.split(" with ", 1)[1].removesuffix(" 1")
                      for step in steps if step.startswith("cmd item replace ")]
            self.assertEqual(grants, INPUTS)
            self.assertEqual([int(re.search(r"data: (-?\d+)\$", step)[1])
                              for step in steps if step.endswith(" Age")], list(AGES[arm]))
            self.assertEqual([int(step.rsplit(" ", 1)[1]) for step in steps
                              if " && tick query completed " in step], list(range(701, 708)))
            self.assertEqual(sum(step.endswith(" && time query gametime") for step in steps), 7)
            self.assertEqual(sum(step.endswith(" UUID") for step in steps), 13)
            self.assertEqual(sum(step.endswith(" Inventory") for step in steps), 7)
            self.assertEqual(sum(" && clear " in step for step in steps), 6)
            self.assertFalse(any(step.startswith(("cmd summon ", "cmd give ", "cmd damage ",
                                                   "cmd kill ", "cmd tick ", "bot physics-tick "))
                                 for step in steps))
            self.assertEqual(steps[-3:], ["stop",
                "reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)",
                r"reject-log (?i)panic|panicked|\[bot\] error"])

    def test_synthetic_valid_two_arms(self):
        for arm in AGES:
            with self.subTest(arm=arm):
                ages, ids, time = self.verify(arm, *synthetic(arm))
                self.assertEqual(ages, AGES[arm])
                self.assertEqual(len(set(ids)), 6)
                self.assertEqual(time, 77)

    def test_clock_pairs_and_one_frozen_age(self):
        with self.assertRaisesRegex(ValueError, "frozen clock"):
            self.verify("candidate", *synthetic("candidate", clock_values=[77] * 6 + [78]))
        out, raw = synthetic("candidate")
        raw[raw.index("The game time is 77 tick(s)")] = "The game time is 78 tick(s)"
        out[out.index("ok: The game time is 77 tick(s)")] = "ok: The game time is 78 tick(s)"
        with self.assertRaisesRegex(ValueError, "frozen clock"):
            self.verify("candidate", out, raw)

    def test_distinct_actor_and_exact_identity_pairs(self):
        valid = [(10, 20, 30, i + 1) for i in range(6) for _ in range(2)]
        for actors in ([valid[0]] * 12, [valid[0], valid[2], *valid[2:]],
                       [receipt.offline_player_uuid()] * 2 + valid[2:]):
            with self.subTest(actors=actors), self.assertRaisesRegex(ValueError, "actor UUID"):
                self.verify("candidate", *synthetic("candidate", actors=actors))

    def test_wrong_arm_and_raw_bit_type(self):
        out, raw = synthetic("baseline")
        with self.assertRaises(ValueError):
            self.verify("candidate", out, raw)
        out, raw = synthetic("candidate")
        raw[raw.index("following entity data: -1b")] = "following entity data: -1"
        out[out.index("ok: following entity data: -1b")] = "ok: following entity data: -1"
        with self.assertRaisesRegex(ValueError, "command/expectation"):
            self.verify("candidate", out, raw)

    def test_exact_server_marker_allows_the_native_logger_prefix(self):
        out, raw = synthetic("candidate")
        out = [line.replace("ok: [Server] ", "ok: [Not Secure] [Server] ") for line in out]
        raw = [line.replace("[Server] ", "[Not Secure] [Server] ") for line in raw]
        ages, _, _ = self.verify("candidate", out, raw)
        self.assertEqual(ages, AGES["candidate"])

    def test_exact_server_marker_not_adjacent_prefix_or_command_echo(self):
        for impostor in (
            "[Server] XMB_NEGATIVE_SPAWN",
            "execute if entity @e run say MB_NEGATIVE_SPAWN",
            "[Server] mb_negative_spawn",
            "[bot] chat: [Server] MB_NEGATIVE_SPAWN",
        ):
            out, raw = synthetic("candidate")
            raw[raw.index("[Server] MB_NEGATIVE_SPAWN")] = impostor
            out[out.index("ok: [Server] MB_NEGATIVE_SPAWN")] = "ok: " + impostor
            with self.subTest(impostor=impostor), self.assertRaisesRegex(ValueError, "server announcement"):
                self.verify("candidate", out, raw)

    def test_missing_or_reordered_actual_reply(self):
        for operation in ("missing", "reordered"):
            out, raw = synthetic("candidate")
            i = raw.index("[Server] MB_NEGATIVE_SPAWN")
            line = raw.pop(i)
            if operation == "reordered":
                raw.insert(raw.index("[Server] MB_TWO_SPAWN") + 1, line)
            with self.subTest(operation=operation), self.assertRaisesRegex(ValueError, "raw boot"):
                self.verify("candidate", out, raw)

    def test_package_stop_and_native_failure_refused(self):
        out, raw = synthetic("candidate")
        with self.assertRaisesRegex(ValueError, "wrong package"):
            self.verify("candidate", out, raw, digest="b" * 64)
        with self.assertRaisesRegex(ValueError, "exit successfully"):
            self.verify("candidate", out, raw, status=1)
        with self.assertRaisesRegex(ValueError, "complete package"):
            self.verify("candidate", out, raw[:-1])
        for marker in receipt.NATIVE_STOP_FAILURES:
            with self.subTest(marker=marker), self.assertRaisesRegex(ValueError, "native stop"):
                self.verify("candidate", out, [*raw, marker])
        transcript, log = sealed(out, raw)
        with self.assertRaisesRegex(ValueError, "packaged-only"):
            receipt.verify("candidate", transcript, log + b"\n", DIGEST, 0)


if __name__ == "__main__":
    unittest.main()
