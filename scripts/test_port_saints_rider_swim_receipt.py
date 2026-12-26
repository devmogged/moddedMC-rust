"""Synthetic negatives for the matched live Volitans rider-swim receipt."""
import hashlib
import unittest

from saints_rider_swim_receipt import verify_arm, verify_pair

SHA = "a" * 64
LOG = (
    f"[mods] SHA256 {SHA} saints-dragons.mmc\n"
    "[scenario] packaged-assets-only=1 boot=1\n"
).encode()


def marker(name):
    return (
        f"> await-cmd 15 {name}$ && execute as tester on vehicle if entity @s[tag=vol_rider_probe] run say {name}\n"
        f"ok: Ravager: {name}\n"
    )


def readings(x, y, z, motion):
    text = ""
    for key, value in zip(("Pos[0]", "Pos[1]", "Pos[2]", "Motion[2]"), (x, y, z, motion), strict=True):
        text += (f"> await-cmd 15 number && data get entity @e[tag=vol_rider_probe,limit=1] {key}\n"
                 f"ok: Ravager has the following entity data: {value}d\n")
    return text


def transcript(after=1034):
    return (
        "> start\n"
        "> bot input none\n"
        + marker("VOL_SWIM_BEFORE")
        + readings(1038.5, 202, 1033.5, 0.0)
        + "> await-cmd 15 game clock && time query gametime\nok: The game time is 1000 tick(s)\n"
        + "> bot input forward\n"
        + r"> await 15 ^\[bot\] chat: [ -~]{0,96}VOL_SWIM_FORWARD_FENCE$" + "\n"
        + "ok: [bot] chat: text VOL_SWIM_FORWARD_FENCE\n"
        + "> cmd tick sprint 12t\n"
        + r"> await 45 commands\.tick\.sprint\.report" + "\n"
        + "ok: commands.tick.sprint.report\n"
        + "> bot input none\n"
        + r"> await 15 ^\[bot\] chat: [ -~]{0,96}VOL_SWIM_STOP_FENCE$" + "\n"
        + "ok: [bot] chat: text VOL_SWIM_STOP_FENCE\n"
        + marker("VOL_SWIM_AFTER")
        + readings(1038.5, 202, after, .05)
        + "> await-cmd 15 game clock && time query gametime\nok: The game time is 1012 tick(s)\n"
        + "> stop\n"
        + f"[scenario] packaged-assets-only: 1 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256={hashlib.sha256(LOG).hexdigest()}\n"
        + "all checks passed; log: scenario.log\n"
    )


class RiderSwimReceiptTest(unittest.TestCase):
    def test_measured_arms(self):
        result = verify_arm(transcript(), LOG, SHA)
        self.assertEqual(result[1][2] - result[0][2], .5)
        arms = {
            name: verify_arm(transcript(after), LOG, SHA)
            for name, after in (("old-default", 1039), ("old-low", 1033.5),
                                ("fixed-default", 1039.1), ("fixed-low", 1034))
        }
        self.assertEqual(verify_pair(arms)["fixed-low"], .5)
        for bad in ("old-low", "fixed-low", "fixed-default"):
            wrong = dict(arms)
            wrong[bad] = arms["fixed-low" if bad == "old-low" else "old-low"]
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify_pair(wrong)

    def test_unowned_or_incomplete_measurement(self):
        good = transcript()
        negatives = (
            good.replace("> cmd tick sprint 12t\n", ""),
            good.replace("ok: commands.tick.sprint.report", "ok: something else"),
            good.replace("ok: [bot] chat: text VOL_SWIM_FORWARD_FENCE", "ok: [bot] chat: UNRELATED"),
            good.replace("The game time is 1012 tick(s)", "The game time is 1011 tick(s)"),
            good.replace("ok: Ravager: VOL_SWIM_AFTER", "ok: unrelated"),
            good.replace("following entity data: 1034d", "following entity data: 1e999d"),
            good.replace("following entity data: 0.0d", "following entity data: 0.2d", 1),
            good.replace("ok: Ravager has the following entity data: 1034d\n", ""),
            good.replace("> stop\n", "> stop\n> stop\n"),
        )
        for bad in negatives:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify_arm(bad, LOG, SHA)

    def test_actual_package_and_log(self):
        good = transcript()
        for log, expected in ((LOG, "b" * 64), (LOG + b"changed\n", SHA),
                              (LOG.replace(b"boot=1", b"boot=2"), SHA), (LOG + LOG, SHA)):
            with self.subTest(log=log, expected=expected), self.assertRaises(ValueError):
                verify_arm(good, log, expected)


if __name__ == "__main__":
    unittest.main()
