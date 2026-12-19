"""Source-only tests for the reviewed Create basin thermal scenario adapter."""

import io
import json
import re
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path, PurePosixPath

import port_jar
from port_basin import basin_steps, case_for, thermal_sources
from port_crafting import opening

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/port-import/cmr-basin-thermal.json"
CMR_RECIPES = ROOT / "tests/fixtures/port-import/cmr-basin-recipes.json"
CMR_PORT = ROOT / "mods/create-more-recipes"
CMR_SCENARIO = ROOT / "tests/scenarios/cmr-basin-thermal.txt"
DEMO = {
    "type": "create:mixing",
    "heatRequirement": "frozen",
    "ingredients": [{"item": "demo:raw"}, {"item": "demo:raw"},
                    {"type": "fluid_stack", "fluid": "minecraft:water", "amount": 250}],
    "results": [{"item": {"id": "demo:finished", "count": 2}}],
}


class ThermalBasinTest(unittest.TestCase):
    def setUp(self):
        self.providers = thermal_sources(json.loads(FIXTURE.read_text(encoding="utf-8")))

    def cmr_recipes(self, port=None):
        port = CMR_PORT if port is None else port
        source = json.loads(CMR_RECIPES.read_text(encoding="utf-8"))
        recipes = source["recipes"]
        self.assertEqual(len(recipes), 5)
        if (port / "Cargo.toml").is_file():
            # Script CI sparsely checks out tests/ and scripts/. A full
            # checkout must also agree with the port's packaged recipe data.
            data = port / "resources/data"
            path = data / "cmr/recipe"
            current = {p.relative_to(data).as_posix(): json.loads(p.read_text(encoding="utf-8"))
                       for family in ("compacting", "mixing") for p in (path / family).glob("*.json")}
            self.assertEqual(recipes, current)
        return recipes

    def test_requires_explicit_provider_without_changing_input_normalization(self):
        normalized = port_jar.target_recipe(DEMO)
        self.assertEqual(normalized["heat_requirement"], "frozen")
        self.assertEqual(normalized["results"], [{"id": "demo:finished", "count": 2}])
        for providers in (None, {"cooled": self.providers["cooled"]}):
            with self.subTest(providers=providers), self.assertRaisesRegex(ValueError, "custom cooling source"):
                case_for(DEMO, {}, {}, {}, thermal=providers)

    def test_audited_cmr_recipes_make_four_thermal_pairs(self):
        totals = {}
        cases = []
        for name, recipe in sorted(self.cmr_recipes().items()):
            path = PurePosixPath(name)
            case = case_for(recipe, {"c:eggs": "minecraft:egg"}, {}, {}, thermal=self.providers)
            case["path"] = name
            cases.append(case)
            totals[path.stem, path.parent.name] = (case["heat"], case["items"], case["fluids"],
                                                  case["products"][0]["id"])
        self.assertEqual(totals, {
            ("frozen_cake", "compacting"): ("none", {"minecraft:egg": 1, "minecraft:sugar": 1,
                "minecraft:snowball": 1}, [], "cmr:frozen_cake_base"),
            ("blue_ice", "mixing"): ("frozen", {"minecraft:packed_ice": 1},
                [{"id": "minecraft:water", "amount": 1000}], "minecraft:blue_ice"),
            ("frozen_cake", "mixing"): ("cooled", {"cmr:frozen_cake_base": 1, "minecraft:blue_ice": 1},
                [{"id": "minecraft:water", "amount": 1000}], "cmr:frozen_cake"),
            ("packed_ice", "mixing"): ("frozen", {"minecraft:ice": 1},
                [{"id": "minecraft:water", "amount": 1000}], "minecraft:packed_ice"),
            ("smithing_press", "mixing"): ("frozen", {"minecraft:smithing_table": 1,
                "create:mechanical_press": 1, "create:iron_sheet": 2}, [], "cmr:smithing_press"),
        })
        text = "\n".join(basin_steps(cases))
        self.assertEqual(text.count(" && kinetics "), 8)
        self.assertEqual(len(re.findall(r"^# .*: insufficient$", text, re.MULTILINE)), 4)
        self.assertEqual(len(re.findall(r"^# .*: qualified$", text, re.MULTILINE)), 4)
        self.assertEqual(text.count("snowman=freezing]{"), 3)
        self.assertEqual(text.count("snowman=cooling]{"), 4)
        scenario = opening(["create", "create-more-recipes"]) + text.splitlines() + [
            "bot quit", "stop", r"reject-log (?i)panicked|trapped|failed to register|That position is not loaded",
        ]
        self.assertEqual(CMR_SCENARIO.read_text(encoding="utf-8"), "\n".join(scenario) + "\n")

    def test_sparse_checkout_uses_all_audited_recipes(self):
        sparse = self.cmr_recipes(CMR_RECIPES.with_name("missing-cmr-port-for-test"))
        self.assertEqual(sparse, self.cmr_recipes())

    def test_both_gallery_images_gated_and_wrong_levels_do_not_pass(self):
        case = case_for(DEMO, {}, {}, {}, thermal=self.providers)
        case["path"] = "demo/recipe/packed.json"
        steps = list(basin_steps([case]))
        def witness(name):
            matches = [row for row in steps if f"Storage moddedmc:basin-thermal-0-{name} " in row]
            self.assertEqual(len(matches), 1)
            return matches[0]
        for label in ("qualified", "insufficient"):
            before = witness(f"{label}-ready")
            self.assertIn('{"Slot":0,"count":2,"id":"demo:raw"}', before)
            self.assertIn('InputTanks[0].TankContent.Fluid{"amount":250,"id":"minecraft:water"}', before)
            self.assertIn("unless data block", before)
            self.assertIn("InputItems.Items[1]", before)
            self.assertIn("OutputItems.Items[0]", before)
            self.assertIn("OutputTanks[1].TankContent.Fluid", before)
        positive = witness("qualified-done")
        self.assertIn("snowman=freezing", positive)
        self.assertIn('{"Slot":0,"count":2,"id":"demo:finished"}', positive)
        self.assertIn("OutputItems.Items[1]", positive)
        self.assertIn("InputItems.Items[0]", positive)
        self.assertIn("unless entity @e[type=minecraft:item", positive)
        negative = witness("insufficient-done")
        self.assertIn("snowman=cooling", negative)
        self.assertIn('{"Slot":0,"count":2,"id":"demo:raw"}', negative)
        self.assertIn("OutputItems.Items[0]", negative)
        self.assertNotIn("demo:finished", negative)
        self.assertIn("InputTanks[0].TankContent.Fluid", negative)

    def test_absent_lower_provider_is_explicit_air_and_legacy_heat_is_unmodified(self):
        case = case_for(DEMO, {}, {}, {}, thermal={"frozen": self.providers["frozen"]})
        case["path"] = "demo/recipe/packed.json"
        self.assertEqual(case["thermal"]["insufficient_heat"], "none")
        self.assertIn("cmd setblock 5 151 1 minecraft:air", list(basin_steps([case])))
        ordinary = dict(DEMO, heatRequirement="superheated")
        old = case_for(ordinary, {}, {}, {})
        new = case_for(ordinary, {}, {}, {}, thermal=self.providers)
        self.assertEqual(old, new)
        self.assertNotIn("thermal", old)
        old["path"] = new["path"] = "demo/recipe/packed.json"
        self.assertEqual(list(basin_steps([old])), list(basin_steps([new])))

    def test_fail_closed_for_untrusted_shapes_and_random_output(self):
        invalid = [
            {"hot": {"block": "demo:cooler"}},
            {"frozen": {"block": "minecraft:air"}},
            {"frozen": {"block": "demo:cooler", "place": "a raw command"}},
            {"frozen": {"block": "demo:cooler", "properties": {"facing": "north] later"}}},
            {"frozen": {"block": "demo:cooler", "nbt": {"id": "demo:arbitrary"}}},
            {"frozen": {"block": "demo:cooler", "nbt": {"ticks": 2**31}}},
            {"frozen": {"block": "demo:cooler", "nbt": {"ticks": {"compound": 1}}}},
            {"frozen": {"block": "demo:cooler"}, "cooled": {"block": "demo:cooler"}},
        ]
        for value in invalid:
            with self.subTest(value=value), self.assertRaises(ValueError):
                thermal_sources(value)
        random = dict(DEMO, results=[{"id": "demo:finished", "chance": .3}])
        with self.assertRaisesRegex(ValueError, "deterministic"):
            case_for(random, {}, {}, {}, thermal=self.providers)

    def test_cli_routes_generic_provider_policy_without_hardcoding_cmr(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            jar = root / "demo.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("data/demo/recipe/packed.json", json.dumps(DEMO))
            port = root / "demo"
            port.mkdir()
            (port / "Cargo.toml").write_text("[package]\n", encoding="utf-8")
            policy = root / "thermal.json"
            policy.write_text(json.dumps({"frozen": {
                "block": "other_addon:frost_bank", "properties": {"active": "true"}, "nbt": {"charge": 1200},
            }}), encoding="utf-8")
            result = root / "mix.txt"
            report = io.StringIO()
            with redirect_stdout(report):
                self.assertEqual(port_jar.main([
                    str(jar), "--port", str(port), "--select", "demo/recipe/*",
                    "--recipe-type", "create:mixing", "--basin", str(result),
                    "--basin-thermal", str(policy), "--mod", "other_addon", "--json",
                ]), 0)
            cases = json.loads(report.getvalue())["basins"]
            self.assertEqual(cases[0]["thermal"]["provider"]["state"], "other_addon:frost_bank[active=true]")
            scene = result.read_text(encoding="utf-8")
            self.assertIn('other_addon:frost_bank[active=true]{"charge":1200}', scene)
            self.assertIn("target/mods/other_addon.mmc", scene)
            self.assertNotIn("cmr:", scene)


if __name__ == "__main__":
    unittest.main()
