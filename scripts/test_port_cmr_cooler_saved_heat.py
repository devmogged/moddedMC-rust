"""Static scene and synthetic receipt controls only; no host/bot execution."""

import hashlib
import re
import unittest

from cmr_cooler_saved_heat_receipt import FIXTURE, expected_steps, offline_uuid, verify
from fast_scenario import read_strict_scenario

CREATE = "1" * 64
CMR = "2" * 64
PACKAGED = (
    "[scenario] packaged-assets-only: 3 complete normal boots, "
    "0 local asset JAR admission/failure lines, log SHA256="
)


def synthetic_receipt(arm, *, drift=False, wrong_player=False):
    """Synthetic output for the parser; not an observed packaged/client log."""
    transcript, raw = [], []
    boot, age, teleport = -1, 0, ""
    for step in expected_steps(arm):
        transcript.append("> " + step)
        if step == "start frozen":
            boot += 1
            age = (11, 22, 33)[boot]
            raw.extend([
                f"[mods] SHA256 {CREATE} create.mmc",
                f"[mods] SHA256 {CMR} create-more-recipes.mmc",
                f"[scenario] packaged-assets-only=1 boot={boot + 1}",
                "Started server; took 1s",
            ])
        elif step == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif step.startswith("cmd tp tester "):
            teleport = " ".join(step.split()[3:6])
        elif step.startswith(("await ", "await-cmd ")):
            pattern = step.split(" ", 2)[2].split(" && ", 1)[0]
            if pattern.startswith("^Storage "):
                name = pattern.split(" ")[1]
                reply = f"Storage {name} has the following contents: {{}}"
            elif " && tick query completed " in step:
                token = int(step.rsplit(" ", 1)[1])
                if drift and token == 579204:
                    age += 1
                reply = f"Completed overworld game time {token}: {age} tick(s)"
            elif step.endswith(" && time query gametime"):
                reply = f"The game time is {age} tick(s)"
            elif " && data get block " in step:
                token = re.search(r"GuardToken\.\*(\d+)", pattern)[1]
                reply = f"The block has the following block data: {{GuardToken: {token}}}"
            elif step.endswith(" && data get entity tester UUID"):
                player = (0, 0, 0, 0) if wrong_player else offline_uuid()
                reply = "tester has the following entity data: [I; " + ", ".join(map(str, player)) + "]"
            elif step.endswith(" && data get entity tester Inventory"):
                reply = "tester has the following entity data: []"
            elif pattern.startswith(r"^\[bot\] joined as "):
                reply = "[bot] joined as tester at 0, 0, 0"
            elif pattern.startswith(r"\[bot\] teleported to "):
                reply = "[bot] teleported to " + teleport
            elif pattern.startswith(r"^\[bot\] block ack "):
                reply = f"[bot] block ack {pattern[-2]}"
            elif pattern == "^Saved the game$":
                reply = "Saved the game"
            elif pattern.startswith("^Found 1 matching item"):
                reply = "Found 1 matching item(s) on player tester"
            elif pattern == "^No items were found on player tester$":
                reply = "No items were found on player tester"
            else:
                raise AssertionError(f"unhandled synthetic step: {step}")
            raw.append(reply)
            transcript.append("  ok: " + reply)
        elif step.startswith("reject-log "):
            transcript.append("  ok: none")
    log = ("\n".join(raw) + "\n").encode()
    transcript += [
        PACKAGED + hashlib.sha256(log).hexdigest(),
        "all checks passed; log: own/scenario.log",
    ]
    return "\n".join(transcript) + "\n", log


def rehash(transcript, previous, log):
    return transcript.replace(hashlib.sha256(previous).hexdigest(), hashlib.sha256(log).hexdigest())


class CoolerSavedHeat(unittest.TestCase):
    def test_both_arms_use_strict_frozen_grammar_and_only_expected_differences(self):
        readme = (FIXTURE / "README.md").read_text(encoding="utf-8")
        self.assertIn("$env:MODDEDMC_BOT_HARNESS = '1'", readme)
        baseline, candidate = (expected_steps(arm) for arm in ("baseline", "candidate"))
        self.assertEqual(len(baseline), len(candidate))
        for arm, steps in (("baseline", baseline), ("candidate", candidate)):
            parsed, _ = read_strict_scenario(FIXTURE / f"{arm}.txt")
            self.assertEqual(parsed, steps)
            self.assertEqual(steps.count("start frozen"), 3)
            self.assertEqual(steps.count("stop"), 3)
            self.assertFalse(any(s.startswith(("cmd tick step", "cmd tick sprint", "cmd tick unfreeze")) for s in steps))
            self.assertEqual(sum(s.startswith("cmd setblock ") for s in steps), 5)
            self.assertEqual(sum(s.startswith("bot use ") for s in steps), 5)
            self.assertEqual(sum(s.startswith("cmd item replace entity tester hotbar.") for s in steps), 4)
            starts = [i for i, step in enumerate(steps) if step == "start frozen"]
            self.assertFalse(any(s.startswith(("cmd setblock ", "bot use ", "cmd item replace ")) for s in steps[starts[2]:]))
            self.assertTrue(steps[-2] == "stop" and steps[-1].startswith("reject-log "))
        differences = [(old, new) for old, new in zip(baseline, candidate) if old != new]
        self.assertEqual(len(differences), 8)
        for phase in ("after", "cold-final"):
            for case in ("byte-zero", "nonboolean", "mismatch"):
                prefix = f"^Storage moddedmc:cmr-cooler-saved-heat-{phase}-{case} "
                old, new = next(pair for pair in differences if prefix in pair[0])
                self.assertIn(prefix, new)
                if case == "byte-zero":
                    self.assertIn("unless data block 1027 200 1026 Goggles", old)
                    self.assertIn("Goggles:1b,TrainHat:1b", new)
                    self.assertIn("burnTimeRemaining:2000", old)
                    self.assertIn("burnTimeRemaining:2000", new)
                elif case == "nonboolean":
                    self.assertIn('Goggles:"",TrainHat:{}', old)
                    self.assertIn("burnTimeRemaining:400", old)
                    self.assertIn("Goggles:1b,TrainHat:1b", new)
                    self.assertIn("burnTimeRemaining:2000", new)
                    self.assertIn("unless data entity tester Inventory[{Slot:1b}]", new)
                else:
                    self.assertIn("snowman=cooling", old)
                    self.assertIn("snowman=freezing", new)
                    self.assertIn("isCreative:1b", old)
                    self.assertIn("isCreative:1b", new)
        self.assertEqual(sum(old.endswith(" && clear tester minecraft:snow_block 0")
                             and new.endswith(" && clear tester minecraft:snow_block 0")
                             for old, new in differences), 2)

    def test_synthetic_receipts_and_wrong_clock_or_identity(self):
        for arm in ("baseline", "candidate"):
            transcript, log = synthetic_receipt(arm)
            self.assertEqual(verify(arm, transcript, log, CREATE, CMR, 0), (11, 22, 33))
            with self.assertRaises(ValueError):
                verify(arm, transcript, log, CREATE, CMR, 1)
            for kinds in ({"drift": True}, {"wrong_player": True}):
                bad, bad_log = synthetic_receipt(arm, **kinds)
                with self.assertRaises(ValueError):
                    verify(arm, bad, bad_log, CREATE, CMR, 0)

    def test_synthetic_raw_missing_receipt_wrong_package_and_native_stop_failure(self):
        transcript, log = synthetic_receipt("candidate")
        missing = log.replace(
            b"Storage moddedmc:cmr-cooler-saved-heat-after-mismatch has the following contents: {}\n",
            b"", 1,
        )
        wrong = log.replace(CREATE.encode(), b"3" * 64, 1)
        for bad in (missing, wrong):
            with self.assertRaises(ValueError):
                verify("candidate", rehash(transcript, log, bad), bad, CREATE, CMR, 0)
        for marker in (
            "Failed to save", "Failed flushing chunk data", "Failed flushing entity data",
            "Failed flushing due regions", "Failed syncing idle regions",
            "Failed writing Chunk to disk", "Failed writing region file",
            "Failed to join map save task during shutdown",
        ):
            bad = log + marker.encode() + b"\n"
            with self.assertRaises(ValueError):
                verify("candidate", rehash(transcript, log, bad), bad, CREATE, CMR, 0)
        unrelated = log + b"Failed to flush packets for client\n"
        self.assertEqual(
            verify("candidate", rehash(transcript, log, unrelated), unrelated, CREATE, CMR, 0),
            (11, 22, 33),
        )


if __name__ == "__main__":
    unittest.main()
