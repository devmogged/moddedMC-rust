"""Synthetic native POI receipt and fixture controls; no server or world access."""

import re
import unittest

import check_poi_region_jobs as check


# Independent expected physical witness layout and receipt samples.
SIDES = {
    "POI614_WARM_EMPTY": -1, "POI614_FIRST_CLAIM": -1, "POI614_FIRST_COLD": -1,
    "POI614_REMOVED": -1, "POI614_ABSENT_HOLD": -1, "POI614_MIRROR_EMPTY": 1,
    "POI614_SECOND_CLAIM": 1, "POI614_SECOND_COLD": 1, "POI614_SECOND_LIVE": 1,
}
TIME = "execute in minecraft:overworld run time query gametime"


def synthetic_receipts(scene):
    console, raw = [], []
    tick = 1234
    side = None
    for step in [s.strip() for s in scene.splitlines() if s.strip() and not s.lstrip().startswith("#")]:
        console.append("> " + step)
        response = None
        if step in ("start", "start frozen"):
            raw.append("Started server; took synthetic")
        elif step == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif step.startswith("cmd tick sprint "):
            tick += int(step.split()[-1][:-1])
        elif step.startswith("await-cmd "):
            _, query = step.split(" && ", 1)
            if query == "execute in minecraft:overworld run seed":
                response = "Seed: [614]"
            elif query == TIME:
                response = f"The game time is {tick} tick(s)"
            elif " run say POI614_" in query:
                marker = query.split(" run say ")[-1]
                response = "[Server] " + marker
                if marker in SIDES:
                    side = SIDES[marker]
            elif query.startswith("execute if entity @e[type=minecraft:villager,tag="):
                response = "Test passed, count: 1"
            elif query.endswith("] UUID"):
                response = ("Villager has the following entity data: [I; 614, 1, 0, 1]"
                            if "tag=poi614_boundary" in query else
                            "Villager has the following entity data: [I; 614, 2, 0, 1]")
            elif query.endswith("] Pos"):
                response = f"Villager has the following entity data: [{side * 2.5}d, 300d, 1032.5d]"
            else:
                raise AssertionError("unexpected modeled query " + query)
        elif step.startswith("await "):
            if "joined as" in step:
                name = re.search(r"joined as ([a-z0-9_]+)", step)[1]
                response = f"[bot] joined as {name} at Vector3 {{ x: 0.5, y: 64.0, z: 0.5 }}"
            elif "The game is frozen" in step:
                response = "The game is frozen"
            elif "commands\\.tick\\.sprint\\.report" in step:
                response = "[bot] chat: commands.tick.sprint.report"
            elif " left the game" in step:
                response = step.split(" ", 2)[2]
            else:
                raise AssertionError("unexpected modeled await " + step)
        elif step.startswith("reject-log "):
            console.append("ok: none")
        if response is not None:
            console.append("ok: " + response)
            raw.append(response)
    console.append("all checks passed; log: owned/scenario.log")
    return "\n".join(console), "\n".join(raw).encode("utf-8")


class PoiRegionJobReceiptTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scene = check.SCENE.read_text(encoding="utf-8")
        cls.console, cls.raw = synthetic_receipts(cls.scene)

    def reject_linked_change(self, old, new, *, count=1):
        self.assertIn(old, self.console)
        with self.assertRaises(ValueError):
            check.verify(self.scene, self.console.replace(old, new, count),
                         self.raw.replace(old.encode(), new.encode(), count))

    def test_full_actual_shape_three_boot_receipt(self):
        result = check.verify(self.scene, self.console, self.raw)
        self.assertEqual(result["boots"], 3)
        self.assertEqual(result["actual_tick_intervals"], [600, 0, 400, 160, 600, 0, 160])
        self.assertEqual(len(result["original_actor_positions"]), 9)
        self.assertEqual(result["original_actor_positions"]["POI614_FIRST_COLD"], ("-2.5", "300", "1032.5"))
        self.assertEqual(result["original_actor_positions"]["POI614_SECOND_COLD"], ("2.5", "300", "1032.5"))

    def test_wrong_actor_and_side_evidence_refused(self):
        self.reject_linked_change("[I; 614, 1, 0, 1]", "[I; 614, 9, 0, 1]")
        self.reject_linked_change("[I; 614, 2, 0, 1]", "[I; 614, 1, 0, 1]")
        for invalid in ("[2.5d, 300d, 1032.5d]", "[-2.5d, 298d, 1032.5d]",
                        "[-2.5d, 300d, 1100d]", "[0d, 300d, 1032.5d]"):
            self.reject_linked_change("[-2.5d, 300d, 1032.5d]", invalid)
        self.reject_linked_change("Test passed, count: 1", "Test passed, count: 2")
        self.reject_linked_change("Seed: [614]", "Seed: [615]")

    def test_cold_pre_tick_and_actual_measured_sprints(self):
        # Changing both raw/console evidence still fails exact native tick
        # deltas. First boot starts clock=1234 and advances to 1834.
        self.reject_linked_change("The game time is 1834 tick(s)", "The game time is 1835 tick(s)")
        # Second cold read is a zero-tick pair at 1834, after warm measurement.
        console = self.console.split("\n")
        raw = self.raw.decode().split("\n")
        warm_clock = "The game time is 1834 tick(s)"
        positions = [i for i, line in enumerate(console) if line == "ok: " + warm_clock]
        raw_positions = [i for i, line in enumerate(raw) if line == warm_clock]
        self.assertGreaterEqual(len(positions), 3)
        console[positions[2]] = "ok: The game time is 1835 tick(s)"
        raw[raw_positions[2]] = "The game time is 1835 tick(s)"
        with self.assertRaises(ValueError):
            check.verify(self.scene, "\n".join(console), "\n".join(raw).encode())
        # A zero-tick bracket alone could hide a startup tick before its
        # first query. Shift both matching cold readbacks; continuity from
        # the last saved warm clock must still refuse it.
        console[positions[1]] = "ok: The game time is 1835 tick(s)"
        raw[raw_positions[1]] = "The game time is 1835 tick(s)"
        with self.assertRaises(ValueError):
            check.verify(self.scene, "\n".join(console), "\n".join(raw).encode())

    def test_no_missing_wrong_or_cross_boot_receipts(self):
        old = "Villager has the following entity data: [I; 614, 1, 0, 1]\n"
        # Remove the cold boot's first identity ACK from the corresponding
        # raw boot only, retaining both warm occurrences.
        boot = self.raw.split(b"Started server; took synthetic")
        self.assertEqual(len(boot), 4)
        boot[2] = boot[2].replace(old.encode(), b"", 1)
        with self.assertRaises(ValueError):
            check.verify(self.scene, self.console, b"Started server; took synthetic".join(boot))
        for bad in (
            self.console.replace("> cmd setblock 0 300 1032 minecraft:composter\n", "", 1),
            self.console.replace("> start frozen", "> start", 1),
            self.console.replace("ok: [Server] POI614_REMOVED\n", "", 1),
            self.console.replace("ok: none\n", "ok: error\n", 1),
        ):
            with self.assertRaises(ValueError):
                check.verify(self.scene, bad, self.raw)
        for bad in (
            self.raw.replace(b"exit-code=0", b"exit-code=1", 1),
            self.raw + b"\nmoddedmc: loaded 1 mods in 1ms",
        ):
            with self.assertRaises(ValueError):
                check.verify(self.scene, self.console, bad)

    def test_literal_scenario_boundary_and_no_cold_actor_recreation(self):
        steps = check.steps(self.scene)
        self.assertEqual(steps.count("start"), 1)
        self.assertEqual(steps.count("start frozen"), 2)
        self.assertEqual(steps.count("stop"), 3)
        self.assertEqual(sum(step.startswith("cmd summon minecraft:villager") for step in steps), 2)
        self.assertFalse(any(step.startswith("cmd summon ") for step in steps[steps.index("stop") + 1:]))
        self.assertTrue(all("UUID:[I;614," in step and "NoAI" not in step and "Brain" not in step
                            for step in steps if step.startswith("cmd summon ")))
        self.assertFalse(any(step.startswith(("cmd data merge entity", "cmd data modify entity", "mods ", "datapack "))
                             for step in steps))
        first = steps.index("cmd setblock 0 300 1032 minecraft:composter")
        removed = steps.index("cmd setblock 0 300 1032 minecraft:stone", first + 1)
        second = steps.index("cmd setblock -1 300 1032 minecraft:composter")
        self.assertLess(first, removed)
        self.assertLess(removed, second)
        self.assertEqual((0 // 16 // 32, -1 // 16 // 32, 1032 // 16 // 32), (0, -1, 2))
        self.assertGreater(1160 - 1032, 48)
        for phase, side in (("FIRST_BEFORE", "west"), ("FIRST_COLD", "west"),
                            ("SECOND_BEFORE", "east"), ("SECOND_COLD", "east")):
            rows = [step for step in steps if f"run say POI614_{phase}_WALL_" in step]
            self.assertTrue(rows)
            actual = {(int(x), int(y), int(z)): block
                      for row in rows
                      for x, y, z, block in re.findall(r"if block (-?\d+) (\d+) (\d+) minecraft:(\w+)", row)}
            left, right, site = (-6, 0, 0) if side == "west" else (-1, 6, -1)
            wanted = {}
            for y in range(300, 303):
                for z in range(1028, 1037):
                    for x in (left, right):
                        wanted[x, y, z] = "composter" if (x, y, z) == (site, 300, 1032) else "stone"
                for x in range(left, right + 1):
                    for z in (1028, 1036):
                        wanted[x, y, z] = "stone"
            self.assertEqual(actual, wanted)
        self.assertEqual(sum(step.endswith("] Pos") for step in steps), 9)
        for phase, site in (("FIRST_CLAIM", 0), ("FIRST_COLD", 0),
                            ("SECOND_CLAIM", -1), ("SECOND_COLD", -1), ("SECOND_LIVE", -1)):
            marker = next(step for step in steps if step.endswith("run say POI614_" + phase))
            self.assertIn(f'UUID:[I;614,1,0,1],VillagerData:{{profession:"minecraft:farmer",level:1}},Xp:0,Brain:', marker)
            self.assertIn(f'pos:[I;{site},300,1032]', marker)
            self.assertIn('pos:[I;5,300,1160]', marker)


if __name__ == "__main__":
    unittest.main()
