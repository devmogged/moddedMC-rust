"""Synthetic negative controls for the read-only cancel-expiry receipt auditor."""
import unittest

from chunky_cancel_expiry import audit

SHA = "a" * 64
BOOT = f"[mods] SHA256 {SHA.upper()} port-chunky.mmc"
LOAD = "INFO moddedmc: loaded port-chunky 0.1.0"
PAUSE = ("[Chunky] Task paused for minecraft:overworld. Processed: 7 chunks "
         "(2.42%), ETA: 0:00:20, Rate: 0.1 cps, Current: 1248, 1492.")
PROMPT = "[bot] chat: [Chunky] Use /chunky confirm to cancel the selected tasks within 60 seconds."
DENIED = "[Chunky] No current action to confirm."
STOP = "[scenario] normal-stop exit-code=0"
EMPTY = "[Chunky] No task is running for minecraft:overworld."


class CancelExpiry(unittest.TestCase):
    def receipt(self):
        return [
            BOOT, LOAD, PAUSE, PROMPT, "[bot] chat: " + DENIED,
            PAUSE.replace("0:00:20", "0:01:21"),
            PROMPT, DENIED, "INFO [Chunky] Task cancelled for minecraft:overworld.",
            "[bot] chat: " + DENIED, STOP, BOOT, LOAD, EMPTY, STOP,
        ]

    def test_ignores_elapsed_display_but_proves_same_cursor(self):
        self.assertEqual(audit(self.receipt(), SHA), ("7", "1248", "1492"))

    def test_refuses_changed_paused_state(self):
        for change in (("7 chunks", "8 chunks"), ("1492", "1493")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                lines = self.receipt()
                lines[5] = lines[5].replace(*change)
                audit(lines, SHA)

    def test_rejects_false_console_claim_and_missing_empty_restart(self):
        for index, replacement in ((7, "[bot] chat: " + DENIED), (13, "unrelated receipt")):
            with self.subTest(index=index), self.assertRaises(ValueError):
                lines = self.receipt()
                lines[index] = replacement
                audit(lines, SHA)

    def test_requires_player_prompts(self):
        for index in (3, 6):
            with self.subTest(index=index), self.assertRaises(ValueError):
                lines = self.receipt()
                lines[index] = PROMPT.removeprefix("[bot] chat: ")
                audit(lines, SHA)

    def test_requires_chunky_load_before_observations_in_each_boot(self):
        for first, second in ((1, 2), (12, 13)):
            with self.subTest(first=first), self.assertRaises(ValueError):
                lines = self.receipt()
                lines[first], lines[second] = lines[second], lines[first]
                audit(lines, SHA)
        lines = self.receipt()
        lines[1] = "[bot] chat: " + LOAD
        with self.assertRaises(ValueError):
            audit(lines, SHA)

    def test_rejects_other_package_and_nonzero_exit(self):
        for index, replacement in ((11, BOOT.replace("A" * 64, "B" * 64)),
                                   (14, STOP.replace("=0", "=1"))):
            with self.subTest(index=index), self.assertRaises(ValueError):
                lines = self.receipt()
                lines[index] = replacement
                audit(lines, SHA)


if __name__ == "__main__":
    unittest.main()
