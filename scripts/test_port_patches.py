"""Exercise release patches, site ordering and updates against a real ZIP and a separate native biome."""

import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

import port_batch
import port_patches
from port_jar import Release


BIOME = "demo/worldgen/biome/garden.json"
PLACED = "demo/worldgen/placed_feature/flowers.json"
SOURCE = "demo/worldgen/configured_feature/patch.json"
TARGET = "demo/worldgen/feature/patch.json"


class PatchImportTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.port = Path(tmp.name).resolve()
        (self.port / "Cargo.toml").touch()
        self.data = self.port / "resources/data"
        self.biome = self.data / BIOME
        self.biome.parent.mkdir(parents=True)
        self.biome.write_text('{"temperature":0.7,"features":[[],["minecraft:stone","minecraft:grass"]]}')
        self.policy = dict(features=["demo:flowers"], replaceable=[], watch={},
                           supports={"demo:herb": "sturdy_up", "demo:flower[open=true]": "bush"})
        self.rules = self.port / "patch-rules.json"
        self.rules.write_text(json.dumps(self.policy))
        self.entries = [dict(weight=3, data=dict(Name="demo:herb")),
                        dict(weight=1, data=dict(Name="demo:flower", Properties=dict(open="true")))]
        self.config = dict(to_place=dict(type="minecraft:weighted_state_provider", entries=self.entries))
        air = dict(type="minecraft:matching_blocks", blocks="minecraft:air")
        inner = dict(feature=dict(type="minecraft:simple_block", config=self.config),
                     placement=[dict(type="minecraft:block_predicate_filter", predicate=air)])
        self.patch = dict(type="minecraft:random_patch", config=dict(tries=20, feature=inner))
        count = dict(type="minecraft:uniform", value=dict(min_inclusive=1, max_inclusive=4))
        self.steps = [dict(type="minecraft:count", count=count), dict(type="minecraft:in_square"),
                      dict(type="minecraft:heightmap", heightmap="WORLD_SURFACE_WG"), dict(type="minecraft:biome")]
        self.source = {SOURCE: self.patch, PLACED: dict(feature="demo:patch", placement=self.steps),
                       BIOME: '{"effects":{"music":1,"music":2},"features":[[],["demo:flowers","minecraft:grass","minecraft:stone"]]}'}

    def jar(self, name="release.jar"):
        path = self.port / name
        with zipfile.ZipFile(path, "w") as jar:
            for key, data in self.source.items():
                jar.writestr("data/" + key, json.dumps(data) if isinstance(data, dict) else data)
        return path

    def run_import(self, *options, status=0):
        with redirect_stdout(io.StringIO()) as out:
            actual = port_patches.main([str(self.jar()), "--port", str(self.port), *options])
        self.assertEqual(actual, status)
        return json.loads(out.getvalue())

    def test_draw_precedes_survival_and_only_selected_biome_membership_changes(self):
        self.assertEqual(len(self.run_import("--check", status=1)["pending"]), 3)
        self.assertFalse((self.data / TARGET).exists())
        self.run_import("--write")
        self.assertEqual(json.loads(self.biome.read_text()),
                         dict(temperature=0.7, features=[[], ["demo:flowers", "minecraft:stone", "minecraft:grass"]]))
        root = json.loads((self.data / PLACED).read_text())
        self.assertEqual(root["placement"][0]["count"],
                         dict(type="minecraft:uniform", min_inclusive=1, max_inclusive=4))
        inner = json.loads((self.data / TARGET).read_text())["config"]["feature"]
        self.assertEqual(inner["placement"][0]["predicate"]["blocks"], "minecraft:air")
        self.assertEqual(inner["feature"]["type"], "minecraft:weighted_random_selector")
        a, b = inner["feature"]["config"]["features"]
        self.assertEqual((a["weight"], b["weight"]), (3, 1))
        self.assertEqual(a["data"]["placement"][0]["predicate"],
                         dict(type="minecraft:has_sturdy_face", offset=[0, -1, 0], direction="up"))
        self.assertEqual(b["data"]["placement"][0]["predicate"]["predicates"][0]["tag"], "minecraft:dirt")
        self.assertEqual(self.run_import("--check")["pending"], [])
        report = port_batch.inspect(dict(jar=str(self.jar()), port=str(self.port)), set())
        self.assertEqual(report["patch_check"]["status"], "matches")
        self.assertEqual([r["path"] for r in report["candidates"]], [BIOME])

    def test_extra_local_patch_biome_membership_requires_review_without_removal(self):
        self.run_import("--write")
        extra_name = "demo/worldgen/biome/local_garden.json"
        extra = self.data / extra_name
        # The local-only biome is otherwise unrelated, and even a textual
        # mention of the selected ID outside its feature lists is harmless.
        unrelated = dict(temperature=0.7, features=[[], ["minecraft:grass"]], note="demo:flowers")
        extra.write_text(json.dumps(unrelated), encoding="utf-8")
        unrelated_bytes = extra.read_bytes()
        self.assertEqual(self.run_import("--check")["pending"], [])
        self.assertEqual(extra.read_bytes(), unrelated_bytes)

        # Unlike a note, a literal placed-feature ID in another biome's
        # generation step would add membership not witnessed by the release.
        # Native JSON accepts repeated unrelated keys; they must not hide
        # the one literal feature list from the local membership review.
        extra.write_text('{"temperature":0.7,"effects":{"water_color":1,"water_color":2},'
                         '"features":[[],["minecraft:grass","demo:flowers"]]}', encoding="utf-8")
        previous = self.jar("previous-extra-local.jar")
        report = port_patches.audit(Release(previous), self.port)
        self.assertEqual(report["status"], "review")
        self.assertIn(extra_name, report["reason"])
        self.assertIn("extra local patch membership", report["reason"])
        self.assertIn("step 1", report["reason"])
        self.assertIn("demo:flowers", report["reason"])

        # A real source change that would normally update the feature must
        # not publish anything while the extra local attachment needs review.
        watched = (self.biome, extra, self.data / TARGET, self.data / PLACED)
        before = {path: path.read_bytes() for path in watched}
        self.patch["config"]["tries"] = 22
        after = self.jar("changed-extra-local.jar")
        with redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit:
            port_patches.main([str(after), "--port", str(self.port), "--against", str(previous), "--write"])
        self.assertEqual(exit.exception.code, 2)
        self.assertIn("extra local patch membership", errors.getvalue())
        self.assertEqual({path: path.read_bytes() for path in watched}, before)

        # Removing the extra membership is a caller decision, never the importer.
        extra.write_bytes(unrelated_bytes)
        self.run_import("--against", str(previous), "--write")
        self.assertEqual(json.loads((self.data / TARGET).read_text())["config"]["tries"], 22)
        self.assertEqual(extra.read_bytes(), unrelated_bytes)

    def test_extra_local_patch_membership_recognizes_default_namespace_and_duplicate_fields(self):
        # The existing policy can select a minecraft-namespace feature.
        minecraft_source = SOURCE.replace("demo/", "minecraft/", 1)
        minecraft_placed = PLACED.replace("demo/", "minecraft/", 1)
        self.source[minecraft_source] = self.source.pop(SOURCE)
        self.source[minecraft_placed] = dict(self.source.pop(PLACED), feature="minecraft:patch")
        self.source[BIOME] = dict(features=[[], ["minecraft:flowers", "minecraft:grass", "minecraft:stone"]])
        self.policy["features"] = ["minecraft:flowers"]
        self.rules.write_text(json.dumps(self.policy), encoding="utf-8")
        self.run_import("--write")
        extra = self.data / "demo/worldgen/biome/local_alias.json"
        # Different namespace and duplicated unrelated feature list values
        # cannot falsely claim the selected canonical feature.
        unrelated = b'{"features":[["demo:flowers"]],"features":[["minecraft:grass"]],"note":"flowers"}'
        extra.write_bytes(unrelated)
        self.assertEqual(self.run_import("--check")["pending"], [])
        self.assertEqual(extra.read_bytes(), unrelated)

        refused = [
            (b'{"features":[["flowers"]]}', False),
            (b'{"effects":{"water_color":1,"water_color":2},"features":[["flowers"]]}', False),
            (b'{"features":[["flowers"]],"features":[["minecraft:grass"]]}', True),
            (b'{"features":[["minecraft:grass"]],"features":[["flowers"]]}', True),
        ]
        for raw, ambiguous in refused:
            with self.subTest(raw=raw):
                extra.write_bytes(raw)
                report = port_patches.audit(Release(self.jar()), self.port)
                self.assertEqual(report["status"], "review")
                self.assertIn("review extra local patch membership", report["reason"])
                self.assertIn("minecraft:flowers", report["reason"])
                self.assertEqual("ambiguous duplicate features" in report["reason"], ambiguous)
                self.assertEqual(extra.read_bytes(), raw)

        # The native loader rejects oversized biome JSON before interpreting
        # feature fields. Do not treat it as an extra valid attachment.
        oversized = b'{"features":[["flowers"]]}' + b" " * (8 << 20)
        extra.write_bytes(oversized)
        self.assertEqual(self.run_import("--check")["pending"], [])
        self.assertEqual(extra.read_bytes(), oversized)

    def test_extra_local_placed_consumer_blocks_changed_configured_feature_only(self):
        previous = self.jar("before-shared-configured.jar")
        self.run_import("--write")
        extra = self.data / "demo/worldgen/placed_feature/local_flowers.json"
        extra.write_bytes((self.data / PLACED).read_bytes())
        extra_biome = self.data / "demo/worldgen/biome/local_patch_consumer.json"
        extra_biome.write_text(self.biome.read_text(encoding="utf-8").replace(
            "demo:flowers", "demo:local_flowers"), encoding="utf-8")
        # An independently authored placed feature is not selected by this
        # policy. With no changed configured holder, leave it alone.
        watched = (self.biome, self.data / TARGET, self.data / PLACED, extra, extra_biome)
        before = {path: path.read_bytes() for path in watched}
        self.assertEqual(self.run_import("--check")["pending"], [])
        self.assertEqual({path: path.read_bytes() for path in watched}, before)

        self.entries[0]["weight"] = 4
        self.steps[0]["count"]["value"]["max_inclusive"] = 5
        after = self.jar("changed-shared-configured.jar")
        with redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit:
            port_patches.main([str(after), "--port", str(self.port), "--against", str(previous), "--write"])
        self.assertEqual(exit.exception.code, 2)
        self.assertIn("review shared configured patch", errors.getvalue())
        self.assertIn("local_flowers.json", errors.getvalue())
        self.assertEqual({path: path.read_bytes() for path in watched}, before)

        # The author, not the importer, can replace that shared reference.
        unrelated = dict(json.loads(extra.read_bytes()), feature="demo:independent")
        extra.write_text(json.dumps(unrelated), encoding="utf-8")
        unrelated_bytes = extra.read_bytes()
        self.run_import("--against", str(previous), "--write")
        feature = json.loads((self.data / TARGET).read_text())["config"]["feature"]["feature"]
        self.assertEqual(feature["config"]["features"][0]["weight"], 4)
        self.assertEqual(json.loads((self.data / PLACED).read_text())["placement"][0]["count"]["max_inclusive"], 5)
        self.assertEqual(extra.read_bytes(), unrelated_bytes)

    def test_extra_local_placed_consumer_default_namespace_and_duplicate_feature_fields(self):
        minecraft_source = SOURCE.replace("demo/", "minecraft/", 1)
        minecraft_placed = PLACED.replace("demo/", "minecraft/", 1)
        minecraft_target = TARGET.replace("demo/", "minecraft/", 1)
        self.source[minecraft_source] = self.source.pop(SOURCE)
        self.source[minecraft_placed] = dict(self.source.pop(PLACED), feature="minecraft:patch")
        self.source[BIOME] = dict(features=[[], ["minecraft:flowers", "minecraft:grass", "minecraft:stone"]])
        self.policy["features"] = ["minecraft:flowers"]
        self.rules.write_text(json.dumps(self.policy), encoding="utf-8")
        previous = self.jar("before-shared-alias.jar")
        self.run_import("--write")
        extra = self.data / "minecraft/worldgen/placed_feature/local_alias.json"
        foreign = self.data / "demo/worldgen/placed_feature/foreign_alias.json"
        foreign.parent.mkdir(parents=True)
        foreign.write_text('{"feature":"patch","placement":[]}', encoding="utf-8")
        self.patch["config"]["tries"] = 22

        for raw in (b'{"feature":"patch","placement":[]}',
                    b'{"feature":"patch","placement":[],"note":1,"note":2}',
                    b'{"feature":"patch","feature":"other","placement":[]}',
                    b'{"feature":"other","feature":"patch","placement":[]}'):
            with self.subTest(raw=raw):
                extra.write_bytes(raw)
                watched = (self.biome, self.data / minecraft_target, self.data / minecraft_placed, extra, foreign)
                before = {path: path.read_bytes() for path in watched}
                report = port_patches.audit(Release(self.jar()), self.port, Release(previous))
                self.assertEqual(report["status"], "review")
                self.assertIn("review shared configured patch", report["reason"])
                self.assertEqual({path: path.read_bytes() for path in watched}, before)

        # Bare IDs are not relative to a foreign namespace. Nonliteral or
        # missing-placement definitions do not establish this dependency.
        for raw in (b'{"feature":"#minecraft:patch","placement":[]}',
                    b'{"feature":{"type":"minecraft:patch"},"placement":[]}',
                    b'{"feature":"patch"}',
                    b'{"feature":"other","placement":[]}'):
            extra.write_bytes(raw)
            report = port_patches.audit(Release(self.jar()), self.port, Release(previous))
            self.assertEqual(report["status"], "differs")
            self.assertEqual(extra.read_bytes(), raw)
        extra.write_text('{"feature":"other","placement":[]}', encoding="utf-8")
        self.run_import("--against", str(previous), "--write")
        self.assertEqual(json.loads((self.data / minecraft_target).read_text())["config"]["tries"], 22)
        self.assertEqual(foreign.read_text(encoding="utf-8"), '{"feature":"patch","placement":[]}')

    def test_extra_foreign_placed_consumer_explicit_configured_id_blocks_all_writes(self):
        previous = self.jar("before-qualified-shared.jar")
        self.run_import("--write")
        extra = self.data / "foreign/worldgen/placed_feature/local_flowers.json"
        extra.parent.mkdir(parents=True)
        extra.write_text('{"feature":"demo:patch","placement":[]}', encoding="utf-8")
        extra_biome = self.data / "foreign/worldgen/biome/local_patch_consumer.json"
        extra_biome.parent.mkdir(parents=True)
        extra_biome.write_text(self.biome.read_text(encoding="utf-8").replace(
            "demo:flowers", "foreign:local_flowers"), encoding="utf-8")
        watched = (self.biome, self.data / TARGET, self.data / PLACED, extra, extra_biome)
        before = {path: path.read_bytes() for path in watched}
        # Nothing changes the selected configured leaf yet.
        self.assertEqual(self.run_import("--check")["pending"], [])
        self.assertEqual({path: path.read_bytes() for path in watched}, before)

        self.patch["config"]["tries"] = 22
        self.steps[0]["count"]["value"]["max_inclusive"] = 5
        after = self.jar("changed-qualified-shared.jar")
        with redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit:
            port_patches.main([str(after), "--port", str(self.port), "--against", str(previous), "--write"])
        self.assertEqual(exit.exception.code, 2)
        self.assertIn("review shared configured patch demo/worldgen/feature/patch.json", errors.getvalue())
        self.assertIn("foreign/worldgen/placed_feature/local_flowers.json", errors.getvalue())
        self.assertEqual({path: path.read_bytes() for path in watched}, before)

        # The foreign record is never admitted or rewritten. Only its exact
        # qualified holder can protect a selected output; a tag or unrelated
        # qualified ID must not imply the same dependency.
        for raw in (b'{"feature":"#demo:patch","placement":[]}',
                    b'{"feature":"foreign:patch","placement":[]}',
                    b'{"feature":"demo:unrelated","placement":[]}'):
            extra.write_bytes(raw)
            report = port_patches.audit(Release(self.jar()), self.port, Release(previous))
            self.assertEqual(report["status"], "differs")
            self.assertEqual(extra.read_bytes(), raw)
        unrelated = extra.read_bytes()
        self.run_import("--against", str(previous), "--write")
        self.assertEqual(json.loads((self.data / TARGET).read_text())["config"]["tries"], 22)
        self.assertEqual(json.loads((self.data / PLACED).read_text())["placement"][0]["count"]["max_inclusive"], 5)
        self.assertEqual(extra.read_bytes(), unrelated)
        self.assertEqual(extra_biome.read_bytes(), before[extra_biome])

    def test_expected_local_minecraft_alias_requires_review_without_rewriting(self):
        minecraft_source = SOURCE.replace("demo/", "minecraft/", 1)
        minecraft_placed = PLACED.replace("demo/", "minecraft/", 1)
        minecraft_target = TARGET.replace("demo/", "minecraft/", 1)
        self.source[minecraft_source] = self.source.pop(SOURCE)
        self.source[minecraft_placed] = dict(self.source.pop(PLACED), feature="minecraft:patch")
        self.source[BIOME] = dict(features=[[], ["minecraft:flowers", "minecraft:grass", "minecraft:stone"]])
        self.policy["features"] = ["minecraft:flowers"]
        self.rules.write_text(json.dumps(self.policy), encoding="utf-8")
        previous = self.jar("before-expected-alias.jar")
        self.run_import("--write")
        qualified = self.biome.read_bytes()
        self.patch["config"]["tries"] = 22
        self.steps[0]["count"]["value"]["max_inclusive"] = 5
        after = self.jar("changed-expected-alias.jar")
        watched = (self.biome, self.data / minecraft_target, self.data / minecraft_placed)

        for step in (0, 1):
            with self.subTest(step=step):
                local = json.loads(qualified)
                if step == 0:
                    # The qualified selected entry remains at the expected
                    # step, but the bare alias creates an unnoticed extra one.
                    local["features"][0].append("flowers")
                else:
                    # An equivalent literal spelling at the expected step
                    # also needs review, not an automatic membership rewrite.
                    local["features"][1] = [
                        "flowers" if name == "minecraft:flowers" else name
                        for name in local["features"][1]
                    ]
                self.biome.write_text(json.dumps(local), encoding="utf-8")
                before = {path: path.read_bytes() for path in watched}
                with redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit:
                    port_patches.main([str(after), "--port", str(self.port),
                                       "--against", str(previous), "--write"])
                self.assertEqual(exit.exception.code, 2)
                self.assertIn(f"review local patch membership alias at step {step}", errors.getvalue())
                self.assertEqual({path: path.read_bytes() for path in watched}, before)

        # Only the selected bare alias is in scope. A caller's unrelated bare
        # entry survives, while the exact qualified membership permits updates.
        local = json.loads(qualified)
        local["features"][0].append("unrelated")
        self.biome.write_text(json.dumps(local), encoding="utf-8")
        unrelated = self.biome.read_bytes()
        self.run_import("--against", str(previous), "--write")
        self.assertEqual(json.loads((self.data / minecraft_target).read_text())["config"]["tries"], 22)
        self.assertEqual(json.loads((self.data / minecraft_placed).read_text())["placement"][0]["count"]["max_inclusive"], 5)
        self.assertEqual(self.biome.read_bytes(), unrelated)

    def test_generated_worldgen_json_byte_boundary_and_exact_existing_encoding(self):
        ordinary = {"text": "café 🌱", "numbers": [1, 2], "nested": {"enabled": True}}
        expected = (json.dumps(ordinary, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
        self.assertEqual(port_patches.encode(ordinary), expected)
        # Measure the real native limit in final UTF-8 bytes, including the
        # trailing newline (not source characters or compact input bytes).
        limit = 8 << 20
        empty = (json.dumps({"text": ""}, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
        padding = limit - len(empty)
        value = {"text": "x" * padding}
        expected = (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
        self.assertEqual(len(expected), limit)
        self.assertEqual(port_patches.encode(value), expected)
        value["text"] += "x"
        with self.assertRaisesRegex(ValueError, "generated worldgen JSON exceeds native 8 MiB limit"):
            port_patches.encode(value)

    def test_weighted_patch_expansion_above_native_json_limit_refuses_all_writes(self):
        previous = self.jar("before-output-size.jar")
        self.run_import("--write")
        watched = (self.biome, self.data / TARGET, self.data / PLACED)
        before = {path: path.read_bytes() for path in watched}
        # Each source weight and state is individually valid; retain both
        # reviewed support choices, but expand the first into many weighted
        # alternatives. The tiny input must not imply an admissible output.
        self.entries.extend(dict(weight=1, data=dict(Name="demo:herb")) for _ in range(10000))
        after = self.jar("expanded-output-size.jar")
        release = Release(after)
        limit = 8 << 20
        self.assertLess(len(release.data[SOURCE][1]), limit)
        translated, _, _ = port_patches.translate(self.patch, self.policy["supports"])
        encoded = (json.dumps(translated, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
        self.assertGreater(len(encoded), limit)
        del translated, encoded

        with redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit:
            port_patches.main([str(after), "--port", str(self.port), "--against", str(previous), "--write"])
        self.assertEqual(exit.exception.code, 2)
        self.assertIn("generated worldgen JSON exceeds native 8 MiB limit", errors.getvalue())
        self.assertEqual({path: path.read_bytes() for path in watched}, before)

    def test_previous_release_required_for_updates_and_edits_block_the_batch(self):
        old = self.jar("old.jar")
        self.run_import("--write")
        self.patch["config"]["tries"] = 22
        self.steps[0]["count"]["value"]["max_inclusive"] = 5
        with self.assertRaisesRegex(ValueError, "local edit"):
            port_patches.compare(Release(self.jar()), self.port)
        self.run_import("--against", str(old), "--write")
        self.assertEqual(json.loads((self.data / TARGET).read_text())["config"]["tries"], 22)
        previous = self.jar("previous.jar")
        self.patch["config"]["tries"] = 24
        (self.data / PLACED).write_text("{}")
        report = port_patches.audit(Release(self.jar()), self.port, Release(previous))
        self.assertIn("local edit", report["reason"])
        self.assertEqual(json.loads((self.data / TARGET).read_text())["config"]["tries"], 22)

    def test_reject_ambiguous_or_moved_attachments_and_changed_helpers(self):
        old = Release(self.jar("old.jar"))
        self.source[BIOME] = '{"features":[],"features":[["demo:flowers"]]}'
        with self.assertRaisesRegex(ValueError, "one biome feature list"):
            port_patches.compare(Release(self.jar()), self.port)
        self.source[BIOME] = dict(features=[["demo:flowers"], []])
        with self.assertRaisesRegex(ValueError, "biome memberships"):
            port_patches.compare(Release(self.jar()), self.port, old)
        self.source[BIOME] = dict(features=[[], ["minecraft:grass", "demo:flowers", "minecraft:stone"]])
        with self.assertRaisesRegex(ValueError, "ambiguous placement"):
            port_patches.compare(Release(self.jar()), self.port)
        self.policy["watch"]["demo/Bush.class"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "support class"):
            port_patches.generate(old, self.policy)

    def test_unreviewed_states_and_custom_or_multiblock_children_stay_manual(self):
        self.entries[0]["data"]["Name"] = "demo:new"
        with self.assertRaisesRegex(ValueError, "survival of demo:new"):
            port_patches.compare(Release(self.jar()), self.port)
        self.entries[0]["data"]["Properties"] = dict(half="lower")
        self.assertIn("multi-block", port_patches.inventory(Release(self.jar()))[0]["review"])
        self.patch["config"]["feature"]["feature"]["type"] = "demo:custom"
        self.assertIn("custom patch child", port_patches.inventory(Release(self.jar()))[0]["review"])

    def test_single_state_needs_no_random_selector_and_keeps_its_filter(self):
        self.config["to_place"] = dict(type="minecraft:simple_state_provider", state=dict(Name="demo:herb"))
        data, _, _ = port_patches.translate(self.patch, self.policy["supports"])
        child = data["config"]["feature"]
        self.assertEqual(child["feature"]["type"], "minecraft:simple_block")
        self.assertEqual([step["predicate"]["type"] for step in child["placement"]],
                         ["minecraft:matching_blocks", "minecraft:has_sturdy_face"])
        self.patch["config"]["tries"] = 256
        with self.assertRaisesRegex(ValueError, "1..255"):
            port_patches.translate(self.patch)

    def test_modern_states_preserve_reviewed_support_and_exact_staged_provider_forms(self):
        old = self.jar("legacy-states.jar")
        self.run_import("--write")
        original = (self.data / TARGET).read_bytes()
        self.entries[0]["data"] = "demo:herb"
        self.entries[1]["data"] = {"id": "demo:flower", "properties": {"open": "true"}}
        report = self.run_import("--against", str(old), "--check", status=1)
        self.assertEqual(report["pending"], [str(self.data / TARGET)])
        self.assertEqual((self.data / TARGET).read_bytes(), original)
        self.run_import("--against", str(old), "--write")
        inner = json.loads((self.data / TARGET).read_text())["config"]["feature"]
        a, b = inner["feature"]["config"]["features"]
        self.assertEqual((a["weight"], b["weight"]), (3, 1))
        for wrapped, source in zip((a, b), self.entries):
            provider = wrapped["data"]["feature"]["config"]["to_place"]
            self.assertEqual(provider["state"], source["data"])
        self.assertEqual(a["data"]["placement"][0]["predicate"],
                         dict(type="minecraft:has_sturdy_face", offset=[0, -1, 0], direction="up"))
        self.assertEqual(b["data"]["placement"][0]["predicate"]["predicates"][0]["tag"], "minecraft:dirt")
        self.assertEqual(self.run_import("--check")["pending"], [])
        report = port_batch.inspect(dict(jar=str(self.jar()), port=str(self.port)), set())
        self.assertEqual(report["worldgen"]["demo:flowers"]["states"],
                         ["demo:flower[open=true]", "demo:herb"])

        # The same modern id-only representation is also a default state.
        old = self.jar("modern-states.jar")
        self.entries[0]["data"] = {"id": "demo:herb"}
        self.assertEqual(self.run_import("--against", str(old), "--write")["pending"],
                         [str(self.data / TARGET)])
        inner = json.loads((self.data / TARGET).read_text())["config"]["feature"]
        self.assertEqual(inner["feature"]["config"]["features"][0]["data"]["feature"]["config"]
                         ["to_place"]["state"], {"id": "demo:herb"})
        self.assertEqual(self.run_import("--check")["pending"], [])

    def test_modern_or_legacy_state_alias_ambiguity_and_half_checks_refuse_staging(self):
        original = self.biome.read_bytes()
        bad_states = [
            {"Name": "demo:herb", "id": "demo:herb"},
            {"Name": "demo:herb", "properties": {}},
            {"id": "demo:herb", "Properties": {}},
            {"id": "demo:herb", "properties": {}, "Properties": {}},
            {"id": "demo:herb", "extra": 1},
            {"id": "demo:herb", "properties": None},
            {"id": "demo:herb", "properties": {"open": True}},
            {"id": "demo:herb", "properties": {"open": "true,false"}},
            {"id": "demo:herb", "properties": {"bad:key": "true"}},
            {"properties": {"open": "true"}}, "#demo:herb", True, None,
        ]
        for state in bad_states:
            with self.subTest(state=state):
                self.entries[0]["data"] = state
                release = Release(self.jar())
                self.assertIn("review", port_patches.inventory(release)[0])
                with self.assertRaises(ValueError):
                    port_patches.compare(release, self.port)
                self.assertFalse((self.data / TARGET).exists())
                self.assertFalse((self.data / PLACED).exists())
                self.assertEqual(self.biome.read_bytes(), original)
        for name, props in [("Name", "Properties"), ("id", "properties")]:
            for half in ["lower", "upper"]:
                self.entries[0]["data"] = {name: "demo:herb", props: {"half": half}}
                self.assertIn("multi-block", port_patches.inventory(Release(self.jar()))[0]["review"])
        for state in ["demo:unreviewed", {"id": "demo:unreviewed"}]:
            self.entries[0]["data"] = state
            with self.assertRaisesRegex(ValueError, "survival of demo:unreviewed"):
                port_patches.compare(Release(self.jar()), self.port)
        for state in ["demo:herb", {"id": "demo:herb"}]:
            self.entries[0]["data"] = state
            with self.assertRaisesRegex(ValueError, "survival of custom block"):
                port_patches.translate(self.patch, dict(self.policy["supports"], **{"demo:herb": "native"}))

    def test_draft_lists_review_decisions_without_granting_ownership(self):
        path = self.jar()
        with zipfile.ZipFile(path, "a") as jar:
            jar.writestr("demo/Plant.class", b"first release")
        release = Release(path)
        draft = port_patches.draft(release, ["demo:flowers"], ["demo/Plant.class"])
        self.assertEqual(draft["supports"], {"demo:flower[open=true]": None, "demo:herb": None})
        with self.assertRaisesRegex(ValueError, "support rule"):
            port_patches.generate(release, draft)
        draft["supports"] = self.policy["supports"]
        self.assertIn(TARGET, port_patches.generate(release, draft)[0])
        with self.assertRaisesRegex(ValueError, "support class"):
            port_patches.generate(Release(self.jar("without.jar")), draft)
