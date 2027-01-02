"""Synthetic negatives for actual Stegonaut custom-spawn admission receipts."""
import hashlib
import unittest

from saints_stegonaut_admission_receipt import verify_arm, verify_config

SHA = "a" * 64
LOG = (
    f"[mods] SHA256 {SHA} saints-dragons.mmc\n"
    "[scenario] packaged-assets-only=1 boot=1\n"
).encode()
HIGH = b"""[stegonaut]
spawningEnabled=true
cavesOnly=true
selectionWeight=100
spawnChance=100
spawnIntervalSeconds=10
minGroupSize=1
maxGroupSize=1

[cindervane]
spawningEnabled=false

[hakuguma]
spawningEnabled=false

[atroxiia]
spawningEnabled=false

[sylvestria]
spawningEnabled=false

[raevyx]
spawningEnabled=false

[volitans]
spawningEnabled=false
"""
ZERO = HIGH.replace(b"selectionWeight=100", b"selectionWeight=0")
DISABLED = HIGH.replace(b"spawningEnabled=true", b"spawningEnabled=false")


def marker(phase):
    return f"> await-cmd 15 {phase}$ && execute if score #seen sd_edge_ticks matches 1 run say {phase}\nok: Server {phase}\n"


def clock(value):
    return f"> await-cmd 15 clock && time query gametime\nok: The game time is {value} tick(s)\n"


def receipt(arm, elapsed=None):
    text = "> start\n> await-cmd 15 seed && execute in minecraft:overworld run seed\nok: Seed: [7526]\n" + marker("STEGO_CONFIG_BEFORE") + clock(2000)
    if arm == "high":
        text += (
            "> await-cmd 130 Test passed && execute if score #seen sd_edge_ticks matches 1\n"
            "ok: Test passed\n" + clock(2000 + (elapsed if elapsed is not None else 203))
            + marker("STEGO_CONFIG_HIGH_AFTER")
            + '> await-cmd 15 exact && data get entity @e[tag=probe] data.moddedmc.mob\n'
            + 'ok: Ravager has the following entity data: "saintsdragons:stegonaut"\n'
            + '> await-cmd 15 uuid && data get entity @e[tag=probe] UUID\n'
            + 'ok: Ravager has the following entity data: [I; 1, -2, 3, 4]\n'
        )
    else:
        text += (
            "> cmd tick sprint 1200t\n"
            + r"> await 240 commands\.tick\.sprint\.report" + "\n"
            + "ok: commands.tick.sprint.report\n" + clock(2000 + (elapsed if elapsed is not None else 1200))
            + marker("STEGO_CONFIG_NEGATIVE_AFTER")
        )
    return (text + "> stop\n"
            + f"[scenario] packaged-assets-only: 1 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256={hashlib.sha256(LOG).hexdigest()}\n"
            + "all checks passed; log: scenario.log\n")


class AdmissionReceiptTest(unittest.TestCase):
    def test_actual_config_and_intervals(self):
        self.assertEqual(verify_arm("high", HIGH, receipt("high"), LOG, SHA), ([2000, 2203], (1, -2, 3, 4)))
        for arm, raw in (("zero", ZERO), ("disabled", DISABLED)):
            self.assertEqual(verify_arm(arm, raw, receipt(arm), LOG, SHA), ([2000, 3200], None))
            with self.assertRaises(ValueError):
                verify_arm(arm, raw, receipt(arm, 1199), LOG, SHA)
        with self.assertRaises(ValueError):
            verify_arm("high", HIGH, receipt("high", 1201), LOG, SHA)

    def test_absolute_deadline(self):
        with self.assertRaises(ValueError):
            verify_arm("high", HIGH, receipt("high", 199), LOG, SHA)
        crossing = receipt("high", 201).replace("is 2000 tick", "is 2199 tick")
        self.assertEqual(verify_arm("high", HIGH, crossing, LOG, SHA)[0],
                         [2199, 2201])

    def test_exact_config_single_gate(self):
        for arm, raw in (("high", ZERO),
                         ("high", HIGH.replace(b"spawnChance=100", b"spawnChance=0")),
                         ("high", HIGH.replace(b"spawnIntervalSeconds=10", b"spawnIntervalSeconds=60")),
                         ("high", HIGH.replace(b"cavesOnly=true", b"cavesOnly=1")),
                         ("high", HIGH.replace(b"[raevyx]", b"[spawning]")), ("zero", DISABLED), ("disabled", HIGH),
                         ("zero", ZERO.replace(b"selectionWeight=0", b"selectionWeight=false")),
                         ("disabled", DISABLED.replace(b"selectionWeight=100", b"selectionWeight=0"))):
            with self.subTest(arm=arm, raw=raw), self.assertRaises(ValueError):
                verify_config(raw, arm)

    def test_wrong_missing_or_unowned_receipts(self):
        good = receipt("high")
        for bad in (good.replace("ok: Seed: [7526]", "ok: Seed: [7527]"),
                    good.replace("ok: Test passed", "ok: unrelated"),
                    good.replace("ok: Server STEGO_CONFIG_HIGH_AFTER", "ok: unrelated"),
                    good.replace("[I; 1, -2, 3, 4]", "[I; 0, 0, 0, 0]"),
                    good.replace('data: "saintsdragons:stegonaut"', 'data: "saintsdragons:raevyx"'),
                    good.replace("> stop\n", "> stop\n> stop\n")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify_arm("high", HIGH, bad, LOG, SHA)
        with self.assertRaises(ValueError):
            verify_arm("zero", ZERO, receipt("zero").replace("> cmd tick sprint 1200t\n", ""), LOG, SHA)
        with self.assertRaises(ValueError):
            verify_arm("zero", ZERO, receipt("zero"), LOG + b"changed", SHA)
        with self.assertRaises(ValueError):
            verify_arm("disabled", DISABLED, receipt("disabled"), LOG, "b" * 64)


if __name__ == "__main__":
    unittest.main()
