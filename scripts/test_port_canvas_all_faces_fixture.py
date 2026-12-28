"""Validate all-four canvas saved-face and paid-wax assertions without launching Minecraft."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


MOUNTS = (
    ("Standing", "1026 105 1028", "farmersdelight:red_canvas_sign",
     "1026 104 1028 up", "white", "black"),
    ("Wall", "1028 105 1028", "farmersdelight:red_canvas_wall_sign",
     "1028 105 1029 north", "white", "black"),
    ("Ceiling", "1024 106 1028", "farmersdelight:blue_hanging_canvas_sign",
     "1024 107 1028 down", "white", "white"),
    ("WallHanging", "1027 106 1028", "farmersdelight:blue_wall_hanging_canvas_sign",
     "1027 106 1029 north", "white", "white"),
)


class CanvasAllFacesFixtureTest(unittest.TestCase):
    def test_each_mount_has_distinct_saved_faces_paid_wax_and_cold_receipts(self):
        path = fast_scenario.ROOT / "tests/scenarios/farmersdelight-canvas-all-faces-wax.txt"
        steps, _ = fast_scenario.read_strict_scenario(path)
        starts = [i for i, step in enumerate(steps) if step == "start"]
        stops = [i for i, step in enumerate(steps) if step == "stop"]
        self.assertEqual(len(starts), 2)
        self.assertEqual(len(stops), 2)
        self.assertLess(starts[0], stops[0])
        self.assertLess(stops[0], starts[1])
        self.assertLess(starts[1], stops[1])
        wax_stack = steps.index("cmd item replace entity tester hotbar.0 with minecraft:honeycomb 4")
        self.assertLess(steps.index("cmd gamemode survival tester"), wax_stack)

        queries = {}
        for index, step in enumerate(steps):
            if not step.startswith("await-cmd "):
                continue
            _, _, command, patterns, compiled = fast_scenario.parse_assertion(
                "await-cmd", step[len("await-cmd "):]
            )
            self.assertEqual(len(patterns), 1)
            queries.setdefault(command, []).append((index, compiled[0]))

        def one(command):
            records = queries[command]
            self.assertEqual(len(records), 1)
            return records[0]

        def exact(record, expected, *wrong):
            _, pattern = record
            self.assertIsNotNone(pattern.search(expected))
            for value in wrong:
                with self.subTest(expected=expected, wrong=value):
                    self.assertIsNone(pattern.search(value))

        def response(pos, value):
            return pos.replace(" ", ", ") + " has the following block data: " + value

        loaded = "execute " + " ".join("if loaded " + row[1] for row in MOUNTS)
        cold_loaded, _ = one(loaded + " run say FD2191ColdLoaded")
        self.assertLess(starts[1], cold_loaded)
        self.assertLess(cold_loaded, stops[1])
        merges = [step for step in steps if step.startswith("cmd data merge block ")]
        self.assertEqual(len(merges), len(MOUNTS))
        self.assertTrue(all("is_waxed" not in step for step in merges))

        honeycomb = queries["clear tester minecraft:honeycomb 0"]
        self.assertEqual(len(honeycomb), len(MOUNTS))
        debits = {}
        for item in ("farmersdelight:red_canvas_sign", "farmersdelight:blue_hanging_canvas_sign"):
            debit = debits[item] = one(f"clear tester {item} 0")
            exact(debit, "No items were found on player tester",
                  "No items were found on player somebody", "Found 1 matching item on player tester")
            self.assertLess(debit[0], wax_stack)

        for i, (name, pos, kind, placement, front_color, back_color) in enumerate(MOUNTS):
            with self.subTest(mount=name):
                placed = one(f"execute if block {pos} {kind} run say FD2191{name}Placed")
                cold = one(f"execute if block {pos} {kind} run say FD2191{name}Cold")
                exact(placed, f"[Server] FD2191{name}Placed", f"[Server] FD2191{name}Cold")
                exact(cold, f"[Server] FD2191{name}Cold", f"[Server] FD2191{name}Placed")
                place_use = steps.index("bot use " + placement)
                self.assertLess(place_use, placed[0])
                item = ("farmersdelight:red_canvas_sign" if i < 2
                        else "farmersdelight:blue_hanging_canvas_sign")
                self.assertLess(placed[0], debits[item][0])
                self.assertLess(cold_loaded, cold[0])

                front = f"FD2191{name}Front"
                back = f"FD2191{name}Back"
                merge = (f'cmd data merge block {pos} {{front_text:{{messages:["{front}","","",""]}},'
                         f'back_text:{{messages:["{back}","","",""]}}}}')
                self.assertEqual(steps.count(merge), 1)
                seeded = steps.index(merge)
                self.assertLess(placed[0], seeded)
                self.assertLess(seeded, wax_stack)
                wax = "bot use " + pos + " north"
                self.assertEqual(steps.count(wax), 1)
                wax_use = steps.index(wax)
                self.assertLess(wax_stack, wax_use)
                self.assertLess(wax_use, stops[0])

                for face, value, other in (("front", front, back), ("back", back, front)):
                    records = queries[f"data get block {pos} {face}_text.messages[0].text"]
                    self.assertEqual(len(records), 3)
                    before, after, saved = records
                    self.assertLess(seeded, before[0])
                    self.assertLess(before[0], wax_use)
                    self.assertLess(wax_use, after[0])
                    self.assertLess(after[0], stops[0])
                    self.assertLess(cold[0], saved[0])
                    self.assertLess(saved[0], stops[1])
                    for record in records:
                        exact(record, response(pos, f'"{value}"'),
                              response(pos, f'"{other}"'), response(pos, f'"{value.lower()}"'),
                              response("0 0 0", f'"{value}"'), response(pos, f'"{value} extra"'))

                for face, color in (("front", front_color), ("back", back_color)):
                    before, saved = queries[f"data get block {pos} {face}_text.color"]
                    self.assertLess(seeded, before[0])
                    self.assertLess(before[0], wax_use)
                    self.assertLess(cold[0], saved[0])
                    self.assertLess(saved[0], stops[1])
                    for record in (before, saved):
                        exact(record, response(pos, f'"{color}"'), response(pos, '"gray"'),
                              response("0 0 0", f'"{color}"'))

                before, after, saved = queries[f"data get block {pos} is_waxed"]
                self.assertLess(seeded, before[0])
                self.assertLess(before[0], wax_use)
                self.assertLess(wax_use, after[0])
                self.assertLess(after[0], stops[0])
                self.assertLess(cold[0], saved[0])
                self.assertLess(saved[0], stops[1])
                exact(before, response(pos, "0b"), response(pos, "1b"), response("0 0 0", "0b"))
                for record in (after, saved):
                    exact(record, response(pos, "1b"), response(pos, "0b"), response("0 0 0", "1b"))

                count = 3 - i
                receipt = honeycomb[i]
                self.assertLess(after[0], receipt[0])
                self.assertLess(receipt[0], stops[0])
                if count:
                    exact(receipt, f"Found {count} matching item(s) on player tester",
                          f"Found {count + 1} matching items on player tester",
                          f"Found {count} matching items on player somebody")
                else:
                    exact(receipt, "No items were found on player tester",
                          "Found 1 matching item on player tester", "No items were found on player somebody")

        self.assertLess(steps.index("bot quit"), stops[0])
        self.assertFalse(any(step.startswith("botstart ") for step in steps[starts[1]:stops[1]]))
        self.assertEqual(steps[-2:], ["stop", r"reject-log (?i)panicked|trapped|failed to register|\[bot\] error"])
        self.assertEqual(fast_scenario._trailing_reject_start(steps), len(steps) - 1)


if __name__ == "__main__":
    unittest.main()
