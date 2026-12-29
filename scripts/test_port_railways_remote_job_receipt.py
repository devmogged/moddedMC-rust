"""The historical remote-job shutdown guard must see both completed boots."""
from pathlib import Path
import unittest

import fast_scenario


ROOT = Path(__file__).resolve().parents[1]
SCENE = ROOT / "tests/scenarios/railways-conductor-remote-job.txt"
EARLY = r"reject (?i)panicked|trapped|failed to register|carrier slots exhausted|\[bot\] error"
PANIC = EARLY.replace("reject ", "reject-log ", 1)
SAVE = "reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)"


class RailwaysRemoteJobReceiptTest(unittest.TestCase):
    def test_terminal_guards_follow_both_original_normal_stops(self):
        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        starts = [i for i, step in enumerate(steps) if step == "start"]
        stops = [i for i, step in enumerate(steps) if step == "stop"]
        self.assertEqual((len(starts), len(stops)), (2, 2))
        self.assertLess(starts[0], stops[0])
        self.assertLess(stops[0], starts[1])
        self.assertLess(starts[1], stops[1])
        self.assertEqual(steps.count("botstart tester"), 2)
        # Keep the exact first save/quit/stop/restart that exposed the old
        # worker panic, and the original early gameplay reject unchanged.
        self.assertEqual(steps[stops[0] - 3:stops[0] + 2], [
            "cmd save-all flush", "await 15 Saved the game", "bot quit", "stop", "start",
        ])
        self.assertEqual(steps[stops[1] - 2:], [
            EARLY, "bot quit", "stop", PANIC, SAVE,
        ])
        self.assertEqual(steps.count(EARLY), 1)
        self.assertEqual(steps.count(PANIC), 1)
        self.assertEqual(steps.count(SAVE), 1)
        # The production fast runner defers just this trailing group until
        # its shared process cleanup and complete retained-console drain.
        self.assertEqual(fast_scenario._trailing_reject_start(steps), len(steps) - 2)

    def test_actual_assertion_parser_recognizes_shutdown_failures(self):
        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        regexes = []
        for line in steps[-2:]:
            verb, arg = line.split(None, 1)
            self.assertEqual(verb, "reject-log")
            waiting, _, query, raw, compiled = fast_scenario.parse_assertion(verb, arg)
            self.assertFalse(waiting)
            self.assertIsNone(query)
            self.assertEqual(raw, [arg])
            self.assertEqual(len(compiled), 1)
            regexes.extend(compiled)
        # Synthetic shape of the issue's reported worker panic, not a fresh
        # or recovered raw runtime log. Both boot epochs use the same guard.
        historical_shape = "thread 'Simulation-2' panicked at pumpkin-data/src/generated/block.rs:598434:9: index out of bounds: len 1, index 24"
        for bad in (
            historical_shape,
            "Failed to save server data",
            "Failed to flush player data",
            "Failed to write chunk",
            "Failed to write region",
        ):
            with self.subTest(line=bad):
                for epoch in (0, 1):
                    complete = ["first boot stopped", "second boot stopped"]
                    complete.insert(epoch + 1, bad)
                    self.assertTrue(any(rx.search(line) for rx in regexes for line in complete))
        for good in ("Saved the game", "server stopped normally", "second boot ready",
                     "failed to save example", "failed to flush example",
                     "failed to write chunk example", "failed to write region example"):
            self.assertFalse(any(rx.search(good) for rx in regexes))


if __name__ == "__main__":
    unittest.main()
