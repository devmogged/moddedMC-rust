"""Synthetic receipt and source-shape controls; do not execute Minecraft."""

import json
import re
import unittest

from check_native_brewing_revision import (
    FIXTURE, MARKER, SPRINT, STOP, TIME_QUERY, expectation, steps, verify,
)

SCENE = FIXTURE.read_text(encoding="utf-8")
STEPS = steps(SCENE)
EXPECTED_MARKERS = (
    "BREW_REV_WARM_READY", "BREW_REV_GEOMETRY", "BREW_REV_DISABLED_OFFER",
    "BREW_REV_DISABLED_REFUSED", "BREW_REV_STOCK_AWKWARD", "BREW_REV_ENABLED_OFFER",
    "BREW_REV_ENABLED_ADMITTED", "BREW_REV_ENABLED_A_PAID", "BREW_REV_ENABLED_B_PAID",
    "BREW_REV_CANCEL_OFFER", "BREW_REV_CANCEL_ACTIVE", "BREW_REV_DISABLED_AGAIN_OFFER",
    "BREW_REV_CANCELLED_UNSPENT", "BREW_REV_DISABLED_AGAIN_REFUSED", "BREW_REV_STOCK_FIRE",
    "BREW_REV_COLD_READY", "BREW_REV_COLD_CANCELLED_UNSPENT", "BREW_REV_COLD_REFUSED",
    "BREW_REV_COLD_STOCK_FIRE", "BREW_REV_COLD_STOCK_OFFER", "BREW_REV_COLD_STILL_UNSPENT",
    "BREW_REV_COLD_STILL_REFUSED", "BREW_REV_COLD_STOCK_LONG",
)
EXPECTED_TICKS = [450, 20, 450, 20, 450, 450]


def synthetic():
    """Construct fabricated parser-only lines, not a native acceptance result."""
    console = []
    log = []
    game_time = 1000
    for step in STEPS:
        console.append("> " + step)
        if step in ("start", "start frozen"):
            log.append("Started server; took 0.0s")
        elif step == "stop":
            log.append(STOP)
        elif step.startswith("reject-log "):
            console.append("ok: none")
        elif match := SPRINT.fullmatch(step):
            game_time += int(match[1])
        elif check := expectation(step):
            pattern, query = check
            if query and (match := MARKER.search(query)):
                response = "[Server] " + match[1]
            elif query == TIME_QUERY:
                response = f"The game time is {game_time} tick(s)"
            elif query and query.endswith(" BrewTime"):
                response = "Brewing Stand has the following block data: 381"
            elif query and query.endswith(" run seed"):
                response = "Seed: [12345]"
            elif query and query.startswith("recipe give "):
                response = "Unlocked 1 recipe"
            elif query and query.startswith("recipe take "):
                response = "Unknown recipe: brewing_revision:sentinel"
            elif "joined as observer" in pattern:
                response = "[bot] joined as observer at Vector3 { x: 0.5, y: 151.0, z: 0.5 }"
            elif "The game is frozen" in pattern:
                response = "The game is frozen"
            elif "sprint" in pattern:
                response = "[bot] chat: commands.tick.sprint.report"
            elif pattern == "Saved the game":
                response = "Saved the game"
            elif pattern == "observer left the game":
                response = "observer left the game"
            else:
                raise AssertionError(f"unhandled synthetic reply for {step}")
            console.append("ok: " + response)
            log.append(response)
    console.append(r"all checks passed; log: run/fixture\scenario.log")
    return "\n".join(console) + "\n", ("\n".join(log) + "\n").encode()


class NativeBrewingRevisionTests(unittest.TestCase):
    def test_opt_in_neutral_datapack_and_real_transfer_paths(self):
        self.assertNotIn("scenarios", FIXTURE.parts)
        self.assertNotIn("client", FIXTURE.parts)
        root = FIXTURE.parent / "datapack"
        files = sorted(path.relative_to(root).as_posix() for path in root.rglob("*") if path.is_file())
        self.assertEqual(files, [
            "data/brewing_revision/recipe/exact_water.json",
            "data/brewing_revision/recipe/nonstandard_input.json",
            "data/brewing_revision/recipe/sentinel.json", "pack.mcmeta",
        ])
        pack = json.loads((root / "pack.mcmeta").read_text(encoding="utf-8"))["pack"]
        self.assertEqual(pack["min_format"], [97, 1])
        self.assertEqual(pack["max_format"], [97, 1])
        recipe_root = root / "data/brewing_revision/recipe"
        nonstandard = json.loads((recipe_root / "nonstandard_input.json").read_text(encoding="utf-8"))
        exact_water = json.loads((recipe_root / "exact_water.json").read_text(encoding="utf-8"))
        self.assertEqual(nonstandard, {
            "type": "minecraft:brewing", "input": {"item": "minecraft:paper"},
            "reagent": {"item": "minecraft:cobblestone"},
            "output": {"id": "minecraft:potion", "components": {
                "minecraft:potion_contents": {"potion": "minecraft:water"},
            }},
        })
        self.assertEqual(exact_water, {
            "type": "minecraft:brewing", "input": {"item": "minecraft:potion",
                "potion_contents": {"potion": "minecraft:water"}},
            "reagent": {"item": "minecraft:quartz"},
            "output": {"id": "minecraft:splash_potion", "components": {
                "minecraft:potion_contents": {"potion": "minecraft:awkward"},
            }},
        })
        self.assertEqual(STEPS[0], "datapack tests/fixtures/native-brewing-revision/datapack native-brewing-revision")
        for line in STEPS:
            self.assertNotRegex(line, r"^(?:mods|config-|start-crash|crash|recover-crash)\b|execute store")
            if check := expectation(line):
                re.compile(check[0])
        self.assertEqual([line for line in STEPS if line.startswith("cmd datapack ")], [
            'cmd datapack disable "file/native-brewing-revision"',
            'cmd datapack enable "file/native-brewing-revision" last',
            'cmd datapack disable "file/native-brewing-revision"',
        ])
        self.assertEqual([line for line in STEPS if line.startswith("start")], ["start", "start frozen"])
        creations = [line for line in STEPS if line.startswith("cmd setblock ")]
        self.assertEqual(len(creations), 7)
        self.assertTrue(all(STEPS.index(line) < STEPS.index('cmd datapack disable "file/native-brewing-revision"')
                            for line in creations))
        self.assertIn("cmd setblock 1029 300 1028 minecraft:hopper[facing=west]", creations)
        self.assertIn("cmd setblock 1028 301 1028 minecraft:hopper[facing=down]", creations)
        self.assertNotIn("cmd item replace block 1028 300 1028 container.3 with minecraft:cobblestone 1", STEPS)
        self.assertNotIn("cmd item replace block 1028 300 1028 container.0 with minecraft:paper 1", STEPS)

    def test_matching_synthetic_receipts_only(self):
        console, log = synthetic()
        result = verify(SCENE, console, log)
        self.assertEqual(result["boots"], 2)
        self.assertEqual(result["markers"], list(EXPECTED_MARKERS))
        self.assertEqual(result["sprint_ticks"], EXPECTED_TICKS)
        self.assertGreater(result["acknowledged_steps"], len(EXPECTED_MARKERS))
        self.assertEqual(len(result["log_sha256"]), 64)

    def test_missing_swapped_or_repeated_commands_and_replies_refused(self):
        console, log = synthetic()
        marker = "ok: [Server] BREW_REV_ENABLED_A_PAID\n"
        variants = (
            console.replace(marker, "", 1),
            console.replace(marker, marker * 2, 1),
            console.replace(marker, "ok: [Server] BREW_REV_ENABLED_B_PAID\n", 1),
            console.replace("> cmd tick sprint 450t", "> cmd tick sprint 1t", 1),
            console.replace("> stop\n", "", 1),
            console.replace("ok: none", "ok: something", 1),
            console.replace("all checks passed;", "2 check(s) failed;", 1),
        )
        for bad in variants:
            with self.subTest(receipt=variants.index(bad)), self.assertRaises(ValueError):
                verify(SCENE, bad, log)

    def test_clock_delta_must_be_actual_even_when_both_receipts_agree(self):
        console, log = synthetic()
        changed = "The game time is 1451 tick(s)"
        console = console.replace("The game time is 1450 tick(s)", changed, 1)
        log = log.replace(b"The game time is 1450 tick(s)", changed.encode(), 1)
        with self.assertRaisesRegex(ValueError, "actual game clock"):
            verify(SCENE, console, log)

    def test_actual_raw_reply_order_boot_boundaries_and_no_mods(self):
        console, log = synthetic()
        target = b"[Server] BREW_REV_COLD_REFUSED\n"
        one_stop = (STOP + "\n").encode()
        moved = log.replace(target, b"", 1).replace(one_stop, target + one_stop, 1)
        for bad in (moved, log.replace(b"[Server] BREW_REV_ENABLED_A_PAID\n", b"", 1),
                    log.replace(one_stop, b"", 1),
                    log.replace(one_stop, b"[scenario] normal-stop exit-code=1\n", 1),
                    log + b"moddedmc: loaded 1 mods in 1.0s\n",
                    log + b"[mods] SHA256 abc unexpected.mmc\n",
                    log + b"moddedmc: using local asset JAR\n"):
            with self.subTest(raw=bad[-100:]), self.assertRaises(ValueError):
                verify(SCENE, console, bad)


if __name__ == "__main__":
    unittest.main()
