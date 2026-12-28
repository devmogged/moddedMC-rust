"""Static qualification fixture checks; neither script nor server is executed."""
from pathlib import Path
import unittest

import fast_scenario


ROOT = Path(__file__).resolve().parents[1]
ORIGINAL = ROOT / "tests/scenarios/railways-conductor-wireless-walk.txt"
SCENE = ROOT / "tests/fixtures/railways-conductor-empty-frequencies/scene.txt"


class EmptyConductorFrequencyFixtureTest(unittest.TestCase):
    def test_extends_original_with_two_strict_ordered_empty_pair_controls(self):
        text = SCENE.read_bytes()
        original = ORIGINAL.read_bytes()
        bodies = {}
        newline = b"\r\n" if b"\r\n" in text else b"\n"
        for phase in ("binding", "warm", "cold"):
            begin = f"# BEGIN railways-empty-frequency {phase}".encode() + newline
            end = f"# END railways-empty-frequency {phase}".encode() + newline
            self.assertEqual(text.count(begin), 1)
            self.assertEqual(text.count(end), 1)
            before, rest = text.split(begin)
            block, after = rest.split(end)
            bodies[phase] = [line for line in block.decode().splitlines()
                             if line and not line.startswith("#")]
            text = before + after
        self.assertEqual(text, original)

        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        old_steps, _ = fast_scenario.read_strict_scenario(ORIGINAL)
        starts = [i for i, line in enumerate(steps) if line == "start"]
        self.assertEqual(len(starts), 2)
        self.assertEqual(steps.count("stop"), 2)
        self.assertEqual(bodies["binding"], ["await 8 Controller frequency bound"])
        self.assertEqual(steps[steps.index("bot click-label Forward") + 1], bodies["binding"][0])
        for phase, start_index, tokens in zip(("warm", "cold"), starts, ((601, 602), (603, 604))):
            prefix = "RailEmpty" + phase.title()
            block = bodies[phase]
            first = steps.index(block[0], start_index)
            self.assertEqual(steps[first:first + len(block)], block)
            self.assertLess(first, steps.index("stop", start_index))
            power = next(i for i, line in enumerate(block) if prefix + "Power$" in line)
            anchor = next(i for i, line in enumerate(block) if prefix + "Anchor$" in line)
            clear = next(i for i, line in enumerate(block) if prefix + "Cleared$" in line)
            self.assertLess(power, block.index("cmd tick freeze"))
            sprint = block.index("cmd tick sprint 60t")
            self.assertLess(block.index("cmd tick freeze"), sprint)
            report = (
                r"await 90 ^\[bot\] chat: [ -~]{0,120}"
                r"(?:commands\.tick\.sprint\.report|Sprint completed with )"
            )
            age = r"await-cmd 15 ^The game time is (?:0|[1-9][0-9]*) tick\(s\)$ && time query gametime"
            count = (r"await-cmd 8 ^Test passed\. Count: 1$ && execute if entity "
                     "@e[type=minecraft:iron_golem,tag=RailEmptyFrequencySubject]")
            uuid = (r"await-cmd 8 following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\]$"
                    " && data get entity @e[type=minecraft:iron_golem,tag=RailEmptyFrequencySubject,limit=1] UUID")
            fences = [
                rf"await-cmd 15 ^Completed overworld game time {token}: (?:0|[1-9][0-9]*) "
                rf"tick\(s\)$ && tick query completed {token}"
                for token in tokens
            ]
            self.assertEqual(block[sprint - 4:sprint], [count, uuid, fences[0], age])
            self.assertEqual(block[sprint + 1:sprint + 6], [report, fences[1], age, count, uuid])
            self.assertEqual(block.count(count), 2)
            self.assertEqual(block.count(uuid), 2)
            self.assertGreater(anchor, sprint + 5)
            clear_power = block.index("cmd setblock 2306 100 2317 minecraft:air")
            self.assertLess(anchor, clear_power)
            self.assertLess(clear_power, block.index("cmd tick unfreeze"))
            self.assertLess(block.index("cmd tick unfreeze"), clear)
            for i, level in ((power, 15), (anchor, 15), (clear, 0)):
                receipt = block[i]
                self.assertIn(f"if data block 2307 100 2317 {{Transmit:{level}}}", receipt)
                self.assertIn("if data block 2307 100 2317 FrequencyFirst ", receipt)
                self.assertIn("if data block 2307 100 2317 FrequencyLast ", receipt)
                self.assertIn("unless data block 2307 100 2317 FrequencyFirst.id ", receipt)
                self.assertIn("unless data block 2307 100 2317 FrequencyLast.id ", receipt)
                self.assertIn("if data block 2307 100 2319 {Transmit:0}", receipt)
                powered = "true" if level else "false"
                self.assertIn("if block 2307 100 2317 create:redstone_link"
                              f"[receiver=false,powered={powered},facing=up]", receipt)
            self.assertIn("tag=RailEmptyFrequencySubject,x=2309.5,y=100,z=2316.5,distance=..1",
                          block[anchor])
            after = first + len(block)
            positive = ("cmd setblock 2306 100 2319 minecraft:redstone_block" if phase == "warm"
                        else "bot action create:controller_forward pressed")
            self.assertGreaterEqual(steps.index(positive, after), after)
            self.assertLess(steps.index(positive, after), steps.index("stop", after))

        # The strict executable parser sees all original verbs in order once
        # the explicit marked blocks have been removed.
        original_projection = list(steps)
        for phase in ("binding", "warm", "cold"):
            block = bodies[phase]
            i = original_projection.index(block[0])
            self.assertEqual(original_projection[i:i + len(block)], block)
            del original_projection[i:i + len(block)]
        self.assertEqual(original_projection, old_steps)
