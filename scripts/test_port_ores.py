"""Guard the complete modifier -> placement -> ore chain across release changes."""

import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from types import SimpleNamespace

import port_batch
import port_ores
import port_worldgen

ROOT = "demo/neoforge/biome_modifier/add_metal.json"
PLACED = "demo/worldgen/placed_feature/metal.json"
SOURCE = "demo/worldgen/configured_feature/vein.json"
TARGET = "demo/worldgen/feature/vein.json"


class OreImportTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.port = Path(tmp.name).resolve()
        (self.port / "Cargo.toml").touch()
        self.output = self.port / "resources/data"
        self.asset_namespace = "demo"
        self.modifier = dict(type="neoforge:add_features", biomes="#minecraft:is_overworld",
                             features="demo:metal", step="underground_ores")
        height = dict(type="minecraft:uniform", min_inclusive=dict(absolute=-40), max_inclusive=dict(absolute=30))
        self.steps = [dict(type="minecraft:count", count=3), dict(type="minecraft:in_square"),
                      dict(type="minecraft:height_range", height=height), dict(type="minecraft:biome")]
        self.target = dict(target=dict(predicate_type="minecraft:tag_match", tag="minecraft:stone_ore_replaceables"),
                           state=dict(Name="demo:metal"))
        self.config = dict(size=5, targets=[self.target], discard_chance_on_air_exposure=0.25)
        self.data = {ROOT: self.modifier, PLACED: dict(feature="demo:vein", placement=self.steps),
                     SOURCE: dict(type="minecraft:ore", config=self.config)}

    def jar(self, name="release.jar"):
        path = self.port / name
        with zipfile.ZipFile(path, "w") as archive:
            for key, value in self.data.items():
                archive.writestr("data/" + key, json.dumps(value) if isinstance(value, dict) else value)
            archive.writestr(f"assets/{self.asset_namespace}/blockstates/metal.json", "{}")
        return str(path)

    def run_import(self, *args, select="demo/neoforge/biome_modifier/*", status=0):
        out = io.StringIO()
        with redirect_stdout(out):
            code = port_ores.main([self.jar(), "--port", str(self.port), "--json", "--select", select, *args])
        self.assertEqual(code, status, out.getvalue())
        return json.loads(out.getvalue())

    def test_placed_output_evidence_is_independent_of_import_eligibility(self):
        del self.data[ROOT]
        self.target["target"] = {"predicate_type": "minecraft:block_match", "block": "demo:rock"}
        self.target["state"]["Properties"] = {"lit": "false"}
        inline = PLACED.replace("metal", "plant")
        self.data[inline] = dict(placement=[], feature=dict(type="minecraft:simple_block", config=dict(
            to_place=dict(type="minecraft:simple_state_provider", state={"Name": "demo:bud"}))))
        rows = port_batch.inspect({"jar": self.jar(), "port": str(self.port)}, set())["worldgen"]
        self.assertEqual(rows["demo:metal"]["states"], ["demo:metal[lit=false]"])
        self.assertEqual(rows["demo:metal"]["configured"], SOURCE)
        self.assertEqual(rows["demo:plant"]["configured"], "inline")
        self.assertEqual(rows["demo:plant"]["states"], ["demo:bud"])
        # Direct simple_block inventory uses the same state codec, including
        # modern properties; this evidence does not admit an ore output rule.
        provider = self.data[inline]["feature"]["config"]["to_place"]
        for state, expected in [
            ("demo:bud", ["demo:bud"]),
            ({"id": "demo:bud", "properties": {"age": "2"}}, ["demo:bud[age=2]"]),
        ]:
            provider["state"] = state
            rows = port_worldgen.inventory(port_ores.Release(self.jar()))
            self.assertEqual(rows["demo:plant"]["states"], expected)
        provider["state"] = {"id": "demo:bud", "Properties": {"age": "2"}}
        self.assertIn("review", port_worldgen.inventory(port_ores.Release(self.jar()))["demo:plant"])
        self.data[TARGET] = self.data[SOURCE]
        self.data[inline]["feature"]["type"] = "demo:custom"
        rows = port_worldgen.inventory(port_ores.Release(self.jar()))
        self.assertIn("conflicting", rows["demo:metal"]["review"])
        self.assertIn("custom", rows["demo:plant"]["review"])

    def test_reload_requires_identical_positions_and_a_nonempty_sample(self):
        args = SimpleNamespace(sample=[["demo:metal", "-17", "4", "-1"]], dimension="minecraft:the_end",
                               worldgen_seed=0)
        queries = port_worldgen.samples(args)
        self.assertEqual(queries[0]["seed"], 0)
        steps = port_worldgen.commands(queries, [])
        self.assertEqual(steps.count("cmd execute in minecraft:the_end run port_check_worldgen"), 2)
        self.assertTrue(any("if loaded -32 4 -16" in s and "if loaded 0 4 16" in s for s in steps))
        hit = "  ok: port_worldgen 0 2 " + "a" * 64 + " -16 5 1\n"
        empty = "  ok: port_worldgen 0 0 " + "b" * 64 + "\n"
        for log, expected in ((hit * 2, "persisted"), (empty * 2, "no sample"),
                              (hit + hit.replace("aa", "ab"), "changed after reload")):
            port_worldgen.apply_results(log, queries)
            self.assertEqual(queries[0]["status"], expected)
        for log in (hit, hit + hit.replace("-16", "16"), empty + "  ok: port_worldgen 0 wrong dimension\n"):
            with self.assertRaises(ValueError):
                port_worldgen.apply_results(log, queries)
        args.dimension = "minecraft:the_end run say unsafe"
        with self.assertRaises(ValueError):
            port_worldgen.samples(args)

    def test_update_follows_unchanged_links_and_does_not_overwrite_an_edit(self):
        old = self.jar("before.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        self.assertFalse((self.output / SOURCE).exists())
        self.assertEqual(self.run_import("--check")["pending"], 0)
        self.config["size"] = 12
        self.assertEqual(self.run_import("--check", "--against", old, status=1)["pending"], 1)
        updated = self.run_import("--write", "--against", old)
        self.assertEqual(updated["ores"][0]["status"][TARGET], "update")
        self.assertEqual(json.loads((self.output / TARGET).read_bytes())["config"]["size"], 12)
        previous = self.jar("second.jar")
        (self.output / TARGET).write_text("{}")
        self.steps[0]["count"] = 2
        report = self.run_import("--write", "--against", previous, status=1)
        self.assertEqual(report["ores"][0]["status"][TARGET], "local edit")
        self.assertEqual(json.loads((self.output / PLACED).read_bytes())["placement"][0]["count"], 3)
        self.assertEqual((self.output / TARGET).read_text(), "{}")
        del self.data[ROOT]
        retired = self.run_import("--write", "--against", previous, select=ROOT, status=1)
        self.assertIn("retired", retired["ores"][0]["review"])
        self.assertTrue((self.output / ROOT).is_file())

    def test_bad_sibling_shared_placement_and_custom_filter_need_review(self):
        other = ROOT.replace("metal", "second")
        self.data[other] = b"{"
        self.run_import("--write", status=1)
        self.data[other] = dict(self.modifier)
        self.assertIn("select all", self.run_import("--write", select=ROOT, status=1)["ores"][0]["review"])
        self.steps[-1]["type"] = "demo:enabled"
        self.assertIn("filter", self.run_import("--write", status=1)["ores"][0]["review"])
        self.assertFalse(self.output.exists())
        self.assertEqual(self.run_import("--write", "--placement-filter", "demo:enabled")["pending"], 4)

    def test_omitted_unadmitted_root_protects_explicit_shared_placement(self):
        old = self.jar("before-unadmitted.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)]
        previous = [path.read_bytes() for path in paths]

        # This direct local reference is clear, but the new root cannot be
        # auto-imported because its biome selector has not been reviewed.
        other = ROOT.replace("metal", "second")
        self.data[other] = dict(self.modifier, biomes="#demo:rare")
        self.steps[0]["count"] = 4
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / other).exists())

        # An unrelated unadmitted root is not a reason to block this update.
        self.data[other]["features"] = "demo:unrelated"
        other_placed = PLACED.replace("metal", "unrelated")
        self.data[other_placed] = dict(feature="demo:unrelated", placement=self.steps)
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["ores"][0]["status"][PLACED], "update")
        self.assertEqual(report["pending"], 1)
        self.assertFalse((self.output / other).exists())
        self.assertFalse((self.output / other_placed).exists())

    def test_omitted_literal_list_root_protects_shared_placed_feature(self):
        old = self.jar("before-list-placed.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)]
        previous = [path.read_bytes() for path in paths]
        other = ROOT.replace("metal", "list")
        self.data[other] = dict(self.modifier, features=["demo:unrelated", "demo:metal"])
        self.steps[0]["count"] = 4

        # The list root is still outside scalar ore admission; nevertheless
        # its literal reference to the selected placed feature is proven.
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / other).exists())

        # An unresolvable sibling cannot erase an independently proven edge.
        self.data[other]["features"] = ["#demo:opaque", "foreign:unrelated", None, "demo:metal"]
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / other).exists())

        # A list containing no explicit local shared reference must not
        # infer ownership of this feature or prevent the normal update.
        self.data[other]["features"] = ["demo:unrelated", "foreign:unrelated"]
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["ores"][0]["status"][PLACED], "update")
        self.assertEqual(report["pending"], 1)
        self.assertFalse((self.output / other).exists())

    def test_omitted_literal_list_root_protects_shared_configured_feature(self):
        old = self.jar("before-list-configured.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)]
        previous = [path.read_bytes() for path in paths]
        other = ROOT.replace("metal", "list")
        second = PLACED.replace("metal", "second")
        self.data[other] = dict(self.modifier, features=["demo:missing", "demo:second"])
        self.data[second] = dict(feature="demo:vein", placement=self.steps)
        self.config["size"] = 12

        # Even when the first placed definition is unavailable, the second
        # has an independently visible reference to the selected target.
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / other).exists())
        self.assertFalse((self.output / second).exists())

        self.data[second]["feature"] = "demo:unrelated"
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["ores"][0]["status"][TARGET], "update")
        self.assertEqual(report["pending"], 1)
        self.assertFalse((self.output / other).exists())
        self.assertFalse((self.output / second).exists())

    def test_omitted_minecraft_literal_alias_ownership_keeps_namespace_fence(self):
        mc_root = ROOT.replace("demo/", "minecraft/", 1)
        mc_placed = PLACED.replace("demo/", "minecraft/", 1)
        mc_source = SOURCE.replace("demo/", "minecraft/", 1)
        mc_target = TARGET.replace("demo/", "minecraft/", 1)
        self.data = {key.replace("demo/", "minecraft/", 1): value for key, value in self.data.items()}
        self.asset_namespace = "minecraft"
        self.modifier["features"] = "minecraft:metal"
        self.data[mc_placed]["feature"] = "minecraft:vein"
        self.target["state"]["Name"] = "minecraft:metal"
        old = self.jar("before-default-list.jar")
        self.assertEqual(self.run_import("--write", select=mc_root)["pending"], 3)
        paths = [self.output / key for key in (mc_root, mc_placed, mc_target)]
        previous = [path.read_bytes() for path in paths]

        # Native holder resolution defaults bare IDs to minecraft. The
        # omitted list still requires review; only the dependency guard
        # recognizes this spelling.
        other = mc_root.replace("metal", "list")
        self.data[other] = dict(self.modifier, features=["#opaque", "foreign:unrelated", "metal"])
        self.steps[0]["count"] = 4
        report = self.run_import("--write", "--against", old, select=mc_root, status=1)
        self.assertEqual(report["ores"][0]["status"][mc_placed], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / other).exists())
        self.assertRaises(ValueError, port_ores.resolve, port_ores.Release(self.jar()), other)

        # A local minecraft placed feature can itself name the configured
        # holder without a namespace, with the same native canonicalization.
        self.steps[0]["count"] = 3
        second = mc_placed.replace("metal", "second")
        self.data[other]["features"] = ["missing", "second"]
        self.data[second] = dict(feature="vein", placement=self.steps)
        self.config["size"] = 12
        report = self.run_import("--write", "--against", old, select=mc_root, status=1)
        self.assertEqual(report["ores"][0]["status"][mc_target], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / second).exists())

        # Scalar ore admission has not changed, and a bare literal in
        # another namespace remains a foreign reference for this guard.
        self.data[other]["features"] = "second"
        release = port_ores.Release(self.jar())
        self.assertRaises(ValueError, port_ores.resolve, release, other)
        self.assertIn(mc_target, port_ores.declared_dependencies(release, other))
        del self.data[other]
        self.data[ROOT] = dict(self.modifier, features=["metal", "second"])
        release = port_ores.Release(self.jar())
        self.assertEqual(port_ores.declared_dependencies(release, ROOT), set())
        report = self.run_import("--write", "--against", old, select=mc_root)
        self.assertEqual(report["ores"][0]["status"][mc_target], "update")
        self.assertEqual(report["pending"], 1)
        self.assertFalse((self.output / ROOT).exists())
        self.assertFalse((self.output / second).exists())
        self.assertEqual(report["ores"][0]["paths"][mc_target], mc_source)

    def test_omitted_retired_root_protects_previously_shared_configured_feature(self):
        other = ROOT.replace("metal", "second")
        other_placed = PLACED.replace("metal", "second")
        self.data[other] = dict(self.modifier, features="demo:second")
        self.data[other_placed] = dict(feature="demo:vein", placement=self.steps)
        old = self.jar("before-retired.jar")
        self.assertEqual(self.run_import("--write")["pending"], 5)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET, other, other_placed)]
        previous = [path.read_bytes() for path in paths]

        # Nothing deleted these native records. They still refer to the same
        # configured feature, even though the new archive retired this root.
        del self.data[other]
        del self.data[other_placed]
        self.config["size"] = 12
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)

    def test_non_ore_step_protects_current_shared_placement_without_admission(self):
        old = self.jar("before-non-ore.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)]
        previous = [path.read_bytes() for path in paths]

        other = ROOT.replace("metal", "plants")
        self.data[other] = dict(self.modifier, step="vegetal_decoration",
                                features=["demo:unrelated", "demo:metal"])
        self.modifier["biomes"] = "#minecraft:is_nether"
        self.steps[0]["count"] = 4

        # Non-ore native consumers never enter ore admission or the wildcard
        # report. Their explicit local dependencies still need protection.
        report = self.run_import("--write", "--against", old, status=1)
        self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertIn("non-ore", report["ores"][0]["review"])
        self.assertEqual(report["ores"][0]["status"][ROOT], "update")
        self.assertEqual([path.read_bytes() for path in paths], previous)
        self.assertFalse((self.output / other).exists())

        # Unknown steps are not native members; tags, foreign and unrelated
        # literal IDs do not imply ownership of the selected local feature.
        self.data[other]["step"] = "unknown_step"
        unrelated = ROOT.replace("metal", "unrelated")
        self.data[unrelated] = dict(self.modifier, step="surface_structures",
                                    features=["demo:unrelated", "#demo:metal", "foreign:metal"])
        report = self.run_import("--write", "--against", old)
        self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
        self.assertEqual(report["ores"][0]["status"][PLACED], "update")
        self.assertEqual(report["pending"], 2)
        self.assertFalse((self.output / other).exists())
        self.assertFalse((self.output / unrelated).exists())

    def test_retired_non_ore_step_protects_previous_shared_configured_feature(self):
        self.assertEqual(self.run_import("--write")["pending"], 3)
        other = ROOT.replace("metal", "plants")
        second = PLACED.replace("metal", "plants")
        self.data[other] = dict(self.modifier, step="surface_structures", features="demo:plants")
        self.data[second] = dict(feature="demo:vein", placement=self.steps)
        old = self.jar("before-retired-non-ore.jar")
        # These independent native records were staged separately. Retiring
        # the source does not delete their existing local data.
        for key in (other, second):
            path = self.output / key
            path.write_text(json.dumps(self.data[key], indent=2) + "\n", encoding="utf-8")
        paths = [self.output / key for key in (ROOT, PLACED, TARGET, other, second)]
        previous = [path.read_bytes() for path in paths]

        del self.data[other]
        del self.data[second]
        self.config["size"] = 12
        self.modifier["biomes"] = "#minecraft:is_nether"
        report = self.run_import("--write", "--against", old, status=1)
        self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
        self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
        self.assertIn("non-ore", report["ores"][0]["review"])
        self.assertEqual(report["ores"][0]["status"][ROOT], "update")
        self.assertEqual([path.read_bytes() for path in paths], previous)

    def test_qualified_foreign_direct_placed_ownership_current_and_retired(self):
        old = self.jar("before-qualified-foreign.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)]
        previous = [path.read_bytes() for path in paths]
        other = ROOT.replace("demo/", "foreign/", 1).replace("metal", "plants")
        self.data[other] = dict(self.modifier, step="vegetal_decoration",
                                features=["#foreign:opaque", "demo:metal"])
        before_foreign = self.jar("before-retired-qualified-foreign.jar")
        # The literal directly identifies the selected placed path, but the
        # guard must not traverse the foreign record into its configured leaf.
        release = port_ores.Release(before_foreign, normalize=False)
        self.assertEqual(port_ores.declared_dependencies(release, other), {PLACED})

        self.steps[0]["count"] = 4
        self.modifier["biomes"] = "#minecraft:is_nether"
        for step in ("underground_ores", "vegetal_decoration"):
            with self.subTest(step=step):
                self.data[other]["step"] = step
                report = self.run_import("--write", "--against", old, select=ROOT, status=1)
                self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
                self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
                self.assertEqual(report["ores"][0]["status"][ROOT], "update")
                self.assertEqual([path.read_bytes() for path in paths], previous)
                self.assertFalse((self.output / other).exists())

        # A prior explicit non-ore consumer is still an independent owner
        # even if the new archive no longer contains its modifier.
        del self.data[other]
        report = self.run_import("--write", "--against", before_foreign, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)

        # Unknown steps, nonliteral tags and unrelated explicit names do not
        # establish this direct ownership. Bare foreign aliases remain fenced.
        self.data[other] = dict(self.modifier, step="unknown_step", features="demo:metal")
        release = port_ores.Release(self.jar(), normalize=False)
        self.assertEqual(port_ores.declared_dependencies(release, other), set())
        self.data[other] = dict(self.modifier, step="vegetal_decoration",
                                features=["#demo:metal", "demo:unrelated", "metal"])
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["ores"][0]["status"][PLACED], "update")
        self.assertEqual(report["pending"], 2)
        self.assertFalse((self.output / other).exists())

    def test_qualified_foreign_configured_ownership_from_existing_local_placed_read(self):
        old = self.jar("before-qualified-configured-owner.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)]
        previous = [path.read_bytes() for path in paths]
        other = ROOT.replace("demo/", "foreign/", 1).replace("metal", "plants")
        other_placed = PLACED.replace("demo/", "foreign/", 1).replace("metal", "plants")
        self.data[other] = dict(self.modifier, step="vegetal_decoration", features="foreign:plants")
        self.data[other_placed] = dict(feature="demo:vein", placement=self.steps)
        before_foreign = self.jar("before-retired-qualified-configured.jar")

        # The placed record is in its own modifier's namespace, so the old
        # guard already reads it. Only the explicit configured leaf is new.
        release = port_ores.Release(before_foreign, normalize=False)
        self.assertEqual(port_ores.declared_dependencies(release, other), {other_placed, TARGET})
        self.config["size"] = 12
        self.modifier["biomes"] = "#minecraft:is_nether"
        for step in ("underground_ores", "vegetal_decoration"):
            with self.subTest(step=step):
                self.data[other]["step"] = step
                report = self.run_import("--write", "--against", old, select=ROOT, status=1)
                self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
                self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
                self.assertEqual(report["ores"][0]["status"][ROOT], "update")
                self.assertEqual(report["ores"][0]["status"][PLACED], "match")
                self.assertEqual([path.read_bytes() for path in paths], previous)
                self.assertFalse((self.output / other).exists())
                self.assertFalse((self.output / other_placed).exists())

        del self.data[other]
        del self.data[other_placed]
        report = self.run_import("--write", "--against", before_foreign, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
        self.assertEqual([path.read_bytes() for path in paths], previous)

        # A missing/unknown step or a nonliteral holder does not add this
        # explicit cross-namespace configured edge. The placed record itself
        # remains governed by the existing same-namespace rules.
        self.data[other] = dict(self.modifier, step="unknown_step", features="foreign:plants")
        self.data[other_placed] = dict(feature="demo:vein", placement=self.steps)
        release = port_ores.Release(self.jar(), normalize=False)
        self.assertEqual(port_ores.declared_dependencies(release, other), {other_placed})
        self.data[other]["step"] = "vegetal_decoration"
        for reference in ("#demo:vein", "vein", {"type": "demo:inline"}, "demo:unrelated"):
            with self.subTest(reference=reference):
                self.data[other_placed]["feature"] = reference
                report = self.run_import("--check", "--against", old, select=ROOT, status=1)
                self.assertNotIn("review", report["ores"][0])
                self.assertEqual(report["ores"][0]["status"][TARGET], "update")
                self.assertEqual([path.read_bytes() for path in paths], previous)
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["pending"], 2)
        self.assertFalse((self.output / other).exists())
        self.assertFalse((self.output / other_placed).exists())

    def test_local_only_qualified_modifier_protects_changed_direct_placed_leaf(self):
        old = self.jar("before-local-only-modifier.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        other = ROOT.replace("demo/", "foreign/", 1).replace("metal", "local_plants")
        other_path = self.output / other
        other_path.parent.mkdir(parents=True)
        other_path.write_text(json.dumps(dict(self.modifier, step="vegetal_decoration",
                                               features="demo:metal")), encoding="utf-8")
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)] + [other_path]
        previous = [path.read_bytes() for path in paths]
        self.assertEqual(self.run_import("--check")["pending"], 0)
        self.assertEqual([path.read_bytes() for path in paths], previous)

        # A direct local declaration is not a configured-chain read. Keep
        # this guard limited to a changed selected placed leaf.
        self.config["size"] = 12
        report = self.run_import("--check", "--against", old, select=ROOT, status=1)
        self.assertNotIn("review", report["ores"][0])
        self.assertEqual(report["ores"][0]["status"][TARGET], "update")
        self.config["size"] = 5

        self.steps[0]["count"] = 4
        self.modifier["biomes"] = "#minecraft:is_nether"
        for step in ("underground_ores", "vegetal_decoration"):
            with self.subTest(step=step):
                # Native deserializes the final value of duplicate object keys.
                raw = ('{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld",'
                       '"features":"demo:unrelated","features":["demo:metal"],'
                       f'"step":"{step}","note":1,"note":2}}').encode()
                other_path.write_bytes(raw)
                before = [path.read_bytes() for path in paths]
                report = self.run_import("--write", "--against", old, select=ROOT, status=1)
                self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
                self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
                self.assertIn("review local biome modifier", report["ores"][0]["review"])
                self.assertIn(other, report["ores"][0]["review"])
                self.assertEqual(report["ores"][0]["status"][ROOT], "update")
                self.assertEqual([path.read_bytes() for path in paths], before)

        # Only the effective explicit qualified holder of a recognized
        # modifier is protected, not unrelated or invalid holder shapes.
        cases = [
            b'{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld","step":"unknown_step","features":"demo:metal"}',
            b'{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld","step":"vegetal_decoration","features":["demo:metal",null]}',
            b'{"type":"neoforge:add_features","biomes":[],"step":"vegetal_decoration","features":"demo:metal"}',
            b'{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld","step":"vegetal_decoration","features":"#demo:metal"}',
            b'{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld","step":"vegetal_decoration","features":"metal"}',
            b'{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld","step":"vegetal_decoration","features":"demo:metal"}'
            + b" " * (8 << 20),
            b'{"type":"neoforge:add_features","biomes":"#minecraft:is_overworld","step":"vegetal_decoration","features":"demo:metal","features":"demo:unrelated"}',
        ]
        for raw in cases:
            other_path.write_bytes(raw)
            report = self.run_import("--check", "--against", old, select=ROOT, status=1)
            self.assertNotIn("review", report["ores"][0])
            self.assertEqual(report["ores"][0]["status"][PLACED], "update")
            self.assertEqual(other_path.read_bytes(), raw)
        unrelated = other_path.read_bytes()
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["pending"], 2)
        self.assertEqual(other_path.read_bytes(), unrelated)

    def test_local_only_qualified_placed_consumer_protects_changed_configured_leaf(self):
        old = self.jar("before-local-only-placed.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        other = PLACED.replace("demo/", "foreign/", 1).replace("metal", "local_plants")
        other_path = self.output / other
        other_path.parent.mkdir(parents=True)
        other_path.write_text('{"feature":"demo:vein","placement":[]}', encoding="utf-8")
        paths = [self.output / key for key in (ROOT, PLACED, TARGET)] + [other_path]
        previous = [path.read_bytes() for path in paths]
        self.assertEqual(self.run_import("--check")["pending"], 0)
        self.assertEqual([path.read_bytes() for path in paths], previous)

        # A record known in either supplied release is not local-only,
        # even if its authored source is damaged.
        local = port_ores.local_data(self.port)
        self.data[other] = dict(feature="demo:vein", placement=[])
        known = port_ores.Release(self.jar("known-local-placed.jar"), normalize=False)
        self.data[other] = '{"broken":'
        damaged = port_ores.Release(self.jar("damaged-local-placed.jar"), normalize=False)
        del self.data[other]
        absent = port_ores.Release(self.jar("absent-local-placed.jar"), normalize=False)
        self.assertEqual(port_ores.local_only_configured_owners(local, absent, None), {TARGET: other})
        self.assertIn(other, damaged.issues)
        for release in (known, damaged):
            self.assertEqual(port_ores.local_only_configured_owners(local, release, None), {})
            self.assertEqual(port_ores.local_only_configured_owners(local, absent, release), {})

        # The direct configured declaration does not own the selected placed
        # record. Preserve independent placed-only updates.
        self.steps[0]["count"] = 4
        report = self.run_import("--check", "--against", old, select=ROOT, status=1)
        self.assertNotIn("review", report["ores"][0])
        self.assertEqual(report["ores"][0]["status"][PLACED], "update")
        self.steps[0]["count"] = 3

        self.config["size"] = 12
        self.modifier["biomes"] = "#minecraft:is_nether"
        for raw in (
            b'{"feature":"demo:vein","placement":[]}',
            b'{"feature":"foreign:unrelated","feature":"demo:vein","placement":[],"note":1,"note":2}',
        ):
            with self.subTest(raw=raw):
                other_path.write_bytes(raw)
                before = [path.read_bytes() for path in paths]
                report = self.run_import("--write", "--against", old, select=ROOT, status=1)
                self.assertEqual([row["root"] for row in report["ores"]], [ROOT])
                self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
                self.assertIn("review local placed feature", report["ores"][0]["review"])
                self.assertIn(other, report["ores"][0]["review"])
                self.assertEqual(report["ores"][0]["status"][ROOT], "update")
                self.assertEqual(report["ores"][0]["status"][PLACED], "match")
                self.assertEqual([path.read_bytes() for path in paths], before)

        cases = [
            b'{"feature":"demo:vein"}',
            b'{"feature":"demo:vein","placement":{}}',
            b'{"feature":"#demo:vein","placement":[]}',
            b'{"feature":"vein","placement":[]}',
            b'{"feature":{"type":"demo:vein"},"placement":[]}',
            b'{"feature":"demo:vein","placement":[]}' + b" " * (8 << 20),
            b'{"feature":"demo:vein","feature":"demo:unrelated","placement":[]}',
        ]
        for raw in cases:
            other_path.write_bytes(raw)
            report = self.run_import("--check", "--against", old, select=ROOT, status=1)
            self.assertNotIn("review", report["ores"][0])
            self.assertEqual(report["ores"][0]["status"][TARGET], "update")
            self.assertEqual(other_path.read_bytes(), raw)
        unrelated = other_path.read_bytes()
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["pending"], 2)
        self.assertEqual(other_path.read_bytes(), unrelated)

    def test_source_owned_unselected_local_edits_protect_direct_qualified_holders(self):
        other_root = ROOT.replace("demo/", "foreign/", 1).replace("metal", "plants")
        other_placed = PLACED.replace("demo/", "foreign/", 1).replace("metal", "plants")
        self.data[other_root] = dict(self.modifier, step="vegetal_decoration", features="foreign:plants")
        self.data[other_placed] = dict(feature="foreign:old", placement=[])
        old = self.jar("before-local-overrides.jar")
        self.assertEqual(self.run_import("--write", select=ROOT)["pending"], 3)
        root_path = self.output / other_root
        placed_path = self.output / other_placed
        for key, path in ((other_root, root_path), (other_placed, placed_path)):
            path.parent.mkdir(parents=True)
            path.write_text(json.dumps(self.data[key], indent=4), encoding="utf-8")

        self.data[other_root]["features"] = "foreign:unrelated"
        self.data[other_placed]["feature"] = "foreign:new"
        self.config["size"] = 12
        self.steps[0]["count"] = 4
        self.modifier["biomes"] = "#minecraft:is_nether"
        selected_paths = (ROOT, PLACED, TARGET)
        paths = [self.output / key for key in selected_paths] + [root_path, placed_path]

        # Semantic equality to either supplied source is not a local edit,
        # even when authored whitespace differs.
        report = self.run_import("--check", "--against", old, select=ROOT, status=1)
        self.assertNotIn("review", report["ores"][0])
        self.assertEqual(report["pending"], 3)
        for key, path in ((other_root, root_path), (other_placed, placed_path)):
            path.write_text(json.dumps(self.data[key], indent=2), encoding="utf-8")
        report = self.run_import("--check", "--against", old, select=ROOT, status=1)
        self.assertNotIn("review", report["ores"][0])
        self.assertEqual(report["pending"], 3)

        # Actual local effective fields now differ from both valid sources.
        root_path.write_text('{"type":"neoforge:add_features","step":"vegetal_decoration",'
                             '"biomes":"#minecraft:is_overworld","features":"foreign:unrelated",'
                             '"features":"demo:metal"}', encoding="utf-8")
        placed_path.write_text('{"feature":"foreign:new","feature":"demo:vein","placement":[]}', encoding="utf-8")
        before = [path.read_bytes() for path in paths]
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
        self.assertEqual(report["ores"][0]["status"][ROOT], "update")
        self.assertIn("review locally edited placed feature", report["ores"][0]["review"])
        self.assertEqual([path.read_bytes() for path in paths], before)

        # These direct owner scans may not treat a selected output as an
        # independent authored override. The existing selected digest checks
        # own that path. A damaged release record cannot establish an edit.
        release = port_ores.Release(self.jar(), normalize=False)
        previous = port_ores.Release(old, normalize=False)
        local = port_ores.local_data(self.port)
        self.assertEqual(list(port_ores.local_override_records(
            local, release, previous, port_ores.ROOT, {other_root})), [])
        self.assertEqual(list(port_ores.local_override_records(
            local, release, previous, "worldgen/placed_feature/", {other_placed})), [])
        saved_root = self.data[other_root]
        saved_placed = self.data[other_placed]
        self.data[other_root] = '{"broken":'
        damaged = port_ores.Release(self.jar("damaged-local-override.jar"), normalize=False)
        self.assertIn(other_root, damaged.issues)
        self.assertEqual(list(port_ores.local_override_records(
            local, damaged, previous, port_ores.ROOT, set(selected_paths))), [])

        # A locally edited owner from the prior release still matters when
        # the new release retires that source record.
        del self.data[other_root]
        del self.data[other_placed]
        report = self.run_import("--write", "--against", old, select=ROOT, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "shared")
        self.assertEqual(report["ores"][0]["status"][TARGET], "shared")
        self.assertEqual([path.read_bytes() for path in paths], before)

        # Unrelated actual edits remain caller-owned and untouched.
        self.data[other_root] = saved_root
        self.data[other_placed] = saved_placed
        root_path.write_text(json.dumps(dict(saved_root, features="foreign:other")), encoding="utf-8")
        placed_path.write_text(json.dumps(dict(saved_placed, feature="foreign:other")), encoding="utf-8")
        unrelated = (root_path.read_bytes(), placed_path.read_bytes())
        report = self.run_import("--write", "--against", old, select=ROOT)
        self.assertEqual(report["pending"], 3)
        self.assertEqual((root_path.read_bytes(), placed_path.read_bytes()), unrelated)

    def test_absolute_trapezoid_ore_height_stages_exact_provider_and_updates(self):
        interval = self.steps[2]["height"]
        interval["type"] = "minecraft:trapezoid"
        old = self.jar("trapezoid-default.jar")

        def assert_staged_placement():
            expected = (json.dumps(self.data[PLACED], indent=2, ensure_ascii=False) + "\n").encode()
            self.assertEqual((self.output / PLACED).read_bytes(), expected)

        report = self.run_import("--write")
        self.assertEqual(report["ores"][0]["heights"], [-40, 30])
        self.assertEqual(report["pending"], 3)
        assert_staged_placement()

        interval["plateau"] = 12
        report = self.run_import("--check", "--against", old, status=1)
        self.assertEqual(report["ores"][0]["status"][PLACED], "update")
        self.assertNotIn("plateau", json.loads((self.output / PLACED).read_bytes())["placement"][2]["height"])
        report = self.run_import("--write", "--against", old)
        self.assertEqual(report["pending"], 1)
        self.assertEqual(report["ores"][0]["heights"], [-40, 30])
        assert_staged_placement()

        # The full signed i16 anchor range has width 65535, safely within the
        # actual native sampler's i32 width. A plateau >= width means uniform.
        old = self.jar("trapezoid-with-plateau.jar")
        interval.update(min_inclusive=dict(absolute=-32768), max_inclusive=dict(absolute=32767),
                        plateau=2**31 - 1)
        report = self.run_import("--write", "--against", old)
        self.assertEqual(report["pending"], 1)
        self.assertEqual(report["ores"][0]["heights"], [-32768, 32767])
        assert_staged_placement()
        self.assertEqual(self.run_import("--check")["pending"], 0)

    def test_invalid_trapezoid_and_existing_unadmitted_height_shapes_refuse_all_writes(self):
        valid = dict(type="minecraft:trapezoid", min_inclusive=dict(absolute=-40),
                     max_inclusive=dict(absolute=30))
        for changed in [
            dict(plateau=True), dict(plateau=-1), dict(plateau=1.5), dict(plateau=2**31),
            dict(plateau=None), dict(extra=1),
            dict(min_inclusive=dict(above_bottom=0)), dict(max_inclusive=dict(below_top=0)),
            dict(min_inclusive=dict(absolute=-32769)), dict(max_inclusive=dict(absolute=32768)),
            dict(min_inclusive=dict(absolute=True)), dict(max_inclusive=dict(absolute=-41)),
            dict(min_inclusive=dict(absolute=0, above_bottom=0)),
            dict(type="minecraft:uniform", plateau=1), dict(type="minecraft:biased_to_bottom"),
            dict(type="demo:trapezoid"),
        ]:
            with self.subTest(changed=changed):
                self.steps[2]["height"] = dict(valid, **changed)
                report = self.run_import("--write", status=1)
                self.assertIn("review", report["ores"][0])
                self.assertFalse(self.output.exists())

    def test_literal_absolute_constant_ore_height_stages_both_forms_and_updates(self):
        def assert_staged_placement():
            expected = (json.dumps(self.data[PLACED], indent=2, ensure_ascii=False) + "\n").encode()
            self.assertEqual((self.output / PLACED).read_bytes(), expected)

        old = self.jar("uniform-height.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        assert_staged_placement()

        # Both documented constant forms preserve their exact authored shape.
        # The report is still an inclusive two-endpoint range, including when
        # both bounds are the same. Exercise both signed i16 endpoints.
        for provider, y in [
            (dict(absolute=-32768), -32768),
            (dict(type="minecraft:constant", value=dict(absolute=-32768)), -32768),
            (dict(type="minecraft:constant", value=dict(absolute=32767)), 32767),
            (dict(absolute=0), 0),
        ]:
            with self.subTest(provider=provider):
                previous = (self.output / PLACED).read_bytes()
                self.steps[2]["height"] = provider
                report = self.run_import("--check", "--against", old, status=1)
                self.assertEqual(report["ores"][0]["status"][PLACED], "update")
                self.assertEqual(report["ores"][0]["heights"], [y, y])
                self.assertEqual((self.output / PLACED).read_bytes(), previous)
                self.assertEqual(self.run_import("--write", "--against", old)["pending"], 1)
                assert_staged_placement()
                self.assertEqual(self.run_import("--check")["pending"], 0)
                old = self.jar("next-height.jar")

    def test_invalid_absolute_constants_and_unchanged_filter_guard_refuse_all_writes(self):
        for value in [
            None, 5, "5", [], {},
            dict(absolute=True), dict(absolute=1.5), dict(absolute=-32769),
            dict(absolute=32768), dict(above_bottom=0), dict(below_top=0),
            dict(relative_to_sea_level=0),
            dict(absolute=0, above_bottom=0), dict(absolute=0, extra=True),
            dict(type="minecraft:constant"), dict(type="minecraft:constant", value=1),
            dict(type="minecraft:constant", value=dict(absolute=True)),
            dict(type="minecraft:constant", value=dict(absolute=32768)),
            dict(type="minecraft:constant", value=dict(absolute=-32769)),
            dict(type="minecraft:constant", value=dict(above_bottom=0)),
            dict(type="minecraft:constant", value=dict(below_top=0)),
            dict(type="minecraft:constant", value=dict(relative_to_sea_level=0)),
            dict(type="minecraft:constant", value=dict(absolute=0, below_top=0)),
            dict(type="minecraft:constant", value=dict(absolute=0), absolute=0),
            dict(type="minecraft:constant", absolute=0),
            dict(type="minecraft:constant", value=dict(absolute=0), plateau=2),
            dict(type="constant", value=dict(absolute=0)),
            dict(type="demo:constant", value=dict(absolute=0)),
        ]:
            with self.subTest(height=value):
                self.steps[2]["height"] = value
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())

        self.steps[2]["height"] = dict(absolute=5)
        self.steps[-1]["type"] = "demo:unreviewed"
        report = self.run_import("--write", status=1)
        self.assertIn("filter", report["ores"][0]["review"])
        self.assertFalse(self.output.exists())

    def test_same_bottom_relative_ore_range_keeps_offsets_separate_from_absolute_heights(self):
        def assert_staged_placement():
            expected = (json.dumps(self.data[PLACED], indent=2, ensure_ascii=False) + "\n").encode()
            self.assertEqual((self.output / PLACED).read_bytes(), expected)

        old = self.jar("absolute-range.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        assert_staged_placement()

        for kind, low, high, extra in [
            # Existing native Saints Worldroot ore uses this relative shape.
            ("minecraft:trapezoid", -80, 80, {}),
            ("minecraft:uniform", -32000, 32000, {}),
            ("minecraft:trapezoid", 4, 5, {"plateau": 1}),
        ]:
            with self.subTest(kind=kind, low=low, high=high):
                previous = (self.output / PLACED).read_bytes()
                self.steps[2]["height"] = dict(type=kind, min_inclusive=dict(above_bottom=low),
                                               max_inclusive=dict(above_bottom=high), **extra)
                report = self.run_import("--check", "--against", old, status=1)
                ore = report["ores"][0]
                self.assertEqual(ore["status"][PLACED], "update")
                self.assertEqual(ore["height_anchor"], "above_bottom")
                self.assertEqual(ore["height_offsets"], [low, high])
                self.assertNotIn("heights", ore)
                self.assertEqual((self.output / PLACED).read_bytes(), previous)
                self.assertEqual(self.run_import("--write", "--against", old)["pending"], 1)
                assert_staged_placement()
                self.assertEqual(self.run_import("--check")["pending"], 0)
                plan = port_batch.inspect(dict(port=str(self.port), jar=self.jar()), set())
                self.assertEqual(plan["ores"][0]["height_anchor"], "above_bottom")
                self.assertEqual(plan["ores"][0]["height_offsets"], [low, high])
                self.assertNotIn("heights", plan["ores"][0])
                old = self.jar("next-relative-height.jar")

        self.steps[2]["height"] = dict(absolute=-12)
        report = self.run_import("--write", "--against", old)
        self.assertEqual(report["pending"], 1)
        ore = report["ores"][0]
        self.assertEqual(ore["heights"], [-12, -12])
        self.assertNotIn("height_anchor", ore)
        self.assertNotIn("height_offsets", ore)
        assert_staged_placement()

    def test_mixed_and_invalid_relative_ore_anchors_refuse_all_writes(self):
        valid = dict(type="minecraft:trapezoid", min_inclusive=dict(above_bottom=-80),
                     max_inclusive=dict(above_bottom=80))
        for changed in [
            dict(min_inclusive=dict(absolute=-80)),
            dict(max_inclusive=dict(absolute=80)),
            dict(min_inclusive=dict(above_bottom=-80, absolute=-80)),
            dict(max_inclusive=dict(above_bottom=80, below_top=0)),
            dict(min_inclusive=dict(below_top=-80), max_inclusive=dict(below_top=80)),
            dict(min_inclusive=dict(relative_to_sea_level=-80), max_inclusive=dict(relative_to_sea_level=80)),
            dict(min_inclusive=dict(above_bottom=True)), dict(max_inclusive=dict(above_bottom=1.5)),
            dict(min_inclusive=dict(above_bottom=-32001)), dict(max_inclusive=dict(above_bottom=32001)),
            dict(min_inclusive=dict(above_bottom=81)), dict(plateau=-1), dict(plateau=True),
            dict(type="minecraft:uniform", plateau=1), dict(type="demo:uniform"),
        ]:
            with self.subTest(changed=changed):
                self.steps[2]["height"] = dict(valid, **changed)
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())

    def test_literal_count_providers_stage_exact_shapes_and_update(self):
        def assert_staged_placement():
            expected = (json.dumps(self.data[PLACED], indent=2, ensure_ascii=False) + "\n").encode()
            self.assertEqual((self.output / PLACED).read_bytes(), expected)

        self.steps[0]["count"] = 1
        old = self.jar("scalar-count.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        assert_staged_placement()

        for provider in [
            dict(type="minecraft:constant", value=4096),
            dict(type="minecraft:uniform", min_inclusive=1, max_inclusive=4096),
            dict(type="minecraft:uniform", min_inclusive=7, max_inclusive=7),
        ]:
            with self.subTest(provider=provider):
                previous = (self.output / PLACED).read_bytes()
                self.steps[0]["count"] = provider
                report = self.run_import("--check", "--against", old, status=1)
                self.assertEqual(report["ores"][0]["status"][PLACED], "update")
                self.assertEqual((self.output / PLACED).read_bytes(), previous)
                self.assertEqual(self.run_import("--write", "--against", old)["pending"], 1)
                assert_staged_placement()
                self.assertEqual(self.run_import("--check")["pending"], 0)
                old = self.jar("next-count.jar")

        # Rarity remains a positive scalar with its original independent bound.
        self.steps[0] = dict(type="minecraft:rarity_filter", chance=2**31 - 1)
        self.assertEqual(self.run_import("--write", "--against", old)["pending"], 1)
        assert_staged_placement()
        self.assertEqual(self.run_import("--check")["pending"], 0)

    def test_invalid_count_providers_and_rarity_refuse_all_writes(self):
        constant = dict(type="minecraft:constant", value=3)
        uniform = dict(type="minecraft:uniform", min_inclusive=1, max_inclusive=4)
        for value in [
            True, 0, -1, 4097, 1.5, "3", None, [3],
            dict(constant, value=True), dict(constant, value=0), dict(constant, value=4097),
            dict(constant, value=uniform), dict(constant, extra=1),
            dict(type="minecraft:constant"),
            dict(uniform, min_inclusive=0), dict(uniform, max_inclusive=4097),
            dict(uniform, min_inclusive=5), dict(uniform, min_inclusive=True),
            dict(uniform, max_inclusive=2.5), dict(uniform, extra=1),
            dict(type="minecraft:uniform", min_inclusive=1),
            dict(type="uniform", min_inclusive=1, max_inclusive=4),
            dict(type="demo:constant", value=3),
            dict(type="minecraft:weighted_list", distribution=[dict(data=3, weight=1)]),
            dict(type="minecraft:clamped", source=3, min_inclusive=1, max_inclusive=4),
        ]:
            with self.subTest(count=value):
                self.steps[0] = dict(type="minecraft:count", count=value)
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())
        for value in [constant, uniform, True, 0, -1, 2**31, 1.5]:
            with self.subTest(chance=value):
                self.steps[0] = dict(type="minecraft:rarity_filter", chance=value)
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())

    def test_random_block_match_preserves_authored_probability_and_updates(self):
        self.target["target"] = dict(predicate_type="minecraft:block_match", block="minecraft:stone")
        old = self.jar("block-target.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        # The native f32 probability accepts boundaries, ordinary fractions,
        # and finite subnormal/rounded values. Staging must not normalize them.
        for value in [0, 0.125, 1e-40, 1]:
            with self.subTest(probability=value):
                previous = (self.output / TARGET).read_bytes()
                self.target["target"] = dict(predicate_type="minecraft:random_block_match",
                                             block="minecraft:stone", probability=value)
                report = self.run_import("--check", "--against", old, status=1)
                self.assertEqual(report["ores"][0]["status"][TARGET], "update")
                self.assertEqual(report["ores"][0]["blocks"], ["demo:metal"])
                self.assertEqual((self.output / TARGET).read_bytes(), previous)
                self.assertEqual(self.run_import("--write", "--against", old)["pending"], 1)
                expected = (json.dumps(self.data[SOURCE], indent=2, ensure_ascii=False) + "\n").encode()
                self.assertEqual((self.output / TARGET).read_bytes(), expected)
                self.assertEqual(self.run_import("--check")["pending"], 0)
                old = self.jar("random-target.jar")

    def test_invalid_random_block_match_refuses_without_partial_writes(self):
        valid = dict(predicate_type="minecraft:random_block_match", block="minecraft:stone", probability=0.5)
        invalid = [dict(valid, probability=n) for n in [
            False, -0.1, 1.01, 2**100, "0.5", None, [0.5], float("nan"), float("inf"), float("-inf"),
        ]] + [
            dict(predicate_type="minecraft:random_block_match", block="minecraft:stone"),
            dict(predicate_type="minecraft:random_block_match", tag="minecraft:stone_ore_replaceables",
                 probability=0.5),
            dict(valid, block="demo:custom"), dict(valid, block="#minecraft:stone"),
            dict(valid, tag="minecraft:stone_ore_replaceables"), dict(valid, extra=0),
            dict(valid, predicate_type="demo:random_block_match"),
            dict(valid, predicate_type="minecraft:random_blockstate_match"),
            dict(valid, predicate_type="minecraft:block_match"),
        ]
        for target in invalid:
            with self.subTest(target=target):
                self.target["target"] = target
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())

    def test_modern_default_state_forms_preserve_ore_output_and_staged_shape(self):
        old = self.jar("legacy-state.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        for state in ["demo:metal", {"id": "demo:metal"}]:
            with self.subTest(state=state):
                previous = (self.output / TARGET).read_bytes()
                self.target["state"] = state
                report = self.run_import("--check", "--against", old, status=1)
                self.assertEqual(report["ores"][0]["blocks"], ["demo:metal"])
                self.assertEqual(report["ores"][0]["status"][TARGET], "update")
                self.assertEqual((self.output / TARGET).read_bytes(), previous)
                self.assertEqual(self.run_import("--write", "--against", old)["pending"], 1)
                expected = (json.dumps(self.data[SOURCE], indent=2, ensure_ascii=False) + "\n").encode()
                self.assertEqual((self.output / TARGET).read_bytes(), expected)
                self.assertEqual(self.run_import("--check")["pending"], 0)
                rows = port_worldgen.inventory(port_ores.Release(self.jar()))
                self.assertEqual(rows["demo:metal"]["states"], ["demo:metal"])
                old = self.jar("next-state.jar")

    def test_default_ore_policy_does_not_admit_properties_or_ambiguous_aliases(self):
        for state in [
            {"Name": "demo:metal", "Properties": {}},
            {"id": "demo:metal", "properties": {"lit": "false"}},
            {"id": "demo:metal", "properties": {}},
            {"Name": "demo:metal", "id": "demo:metal"},
            {"id": "demo:metal", "Properties": {}},
            {"Name": "demo:metal", "properties": {}},
            {"id": "demo:metal", "extra": True},
            {"id": "demo:unknown"}, {"id": "other:metal"},
            "demo:unknown", "other:metal", "#demo:metal", True, None,
        ]:
            with self.subTest(state=state):
                self.target["state"] = state
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())

    def test_ore_output_respects_native_json_byte_limit_without_partial_writes(self):
        # This is a grammar-only synthetic substrate name, not a registry-validity
        # or terrain test. Its raw archive member is below Release's larger limit.
        before = self.jar("before-size.jar")

        def configured_bytes():
            return (json.dumps(self.data[SOURCE], indent=2, ensure_ascii=False) + "\n").encode()

        initial = configured_bytes()
        self.assertEqual(self.run_import("--write")["pending"], 3)
        self.assertEqual((self.output / TARGET).read_bytes(), initial)
        substrate = self.target["target"]["tag"]
        self.target["target"]["tag"] = substrate + "x" * (port_ores.MAX_NATIVE_WORLDGEN_JSON - len(initial))
        boundary = configured_bytes()
        self.assertEqual(len(boundary), port_ores.MAX_NATIVE_WORLDGEN_JSON)
        self.assertEqual(self.run_import("--write", "--against", before)["pending"], 1)
        self.assertEqual((self.output / TARGET).read_bytes(), boundary)
        previous = self.jar("boundary-size.jar")
        watched = {path: (self.output / path).read_bytes() for path in (ROOT, PLACED, TARGET)}

        # A simultaneous valid placement update must not be published when the
        # configured feature would exceed the native reader's final byte limit.
        self.steps[0]["count"] = 4
        self.target["target"]["tag"] += "x"
        self.assertEqual(len(configured_bytes()), port_ores.MAX_NATIVE_WORLDGEN_JSON + 1)
        report = self.run_import("--write", "--against", previous, status=1)
        self.assertEqual(report["pending"], 1)
        row, = report["ores"]
        self.assertEqual(row["status"][TARGET], "oversized")
        self.assertIn("generated worldgen JSON exceeds native size limit", row["review"])
        self.assertEqual({path: (self.output / path).read_bytes() for path in watched}, watched)

    def test_unsafe_shapes_have_no_partial_writes(self):
        for mapping, key, value in [
            (self.data, SOURCE, None),
            (self.data, TARGET, self.data[SOURCE]),
            (self.target, "state", dict(Name="demo:unknown")),
            (self.target, "state", dict(Name="other:block")),
            (self.data[PLACED], "placement", self.steps[::-1]),
            (self.config, "size", True),
            (self.modifier, "features", "demo:../other"),
            (self.modifier, "biomes", "#demo:custom"),
        ]:
            with self.subTest(key=key, value=value):
                prior = mapping.pop(key, None)
                if value is not None:
                    mapping[key] = value
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())
                mapping.pop(key, None)
                if prior is not None:
                    mapping[key] = prior

    def test_pack_scan_reports_the_native_feature_path_and_leaf_drift(self):
        entry = dict(port=str(self.port), jar=self.jar())
        plan = port_batch.inspect(entry, set())
        self.assertEqual(plan["ores"][0]["paths"][TARGET], SOURCE)
        self.assertEqual(plan["ores"][0]["heights"], [-40, 30])
        self.run_import("--write")
        self.assertEqual(port_batch.inspect(entry, set())["candidates"], [])
        previous = self.jar("previous.jar")
        self.config["size"] = 8
        plan = port_batch.inspect(dict(entry, jar=self.jar(), against=previous), set())
        self.assertEqual(plan["ores"][0]["status"][TARGET], "update")
