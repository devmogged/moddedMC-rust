"""Keep recipe switches tied to declarations and the matching Fabric pack."""

import contextlib
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_features as features
import port_filters
from port_classfile import IndexedReleaseHashes
from port_jar import Release


class Features(unittest.TestCase):
    def setUp(self):
        self.key = "demo:mob/mask"
        self.owner = "demo/Settings"
        self.entry = (self.owner, "<init>", "()V")
        feature = features.TYPE
        self.code = [
            ("INSTANCE",), ("LOAD", "0"), ("STRING", "demo"),
            ("INVOKESPECIAL", features.BASE, "<init>", "(Ljava/lang/String;)V"),
            ("LOAD", "0"), ("LOAD", "0"), ("INT", "0"), ("STRING", "mob/mask"),
            ("INT", "1"), ("ARRAY", "java/lang/String"), ("DUP",), ("INT", "0"), ("TEXT",), ("AASTORE",),
            ("INVOKEVIRTUAL", self.owner, "feature", f"(ZLjava/lang/String;[Ljava/lang/String;){feature}"),
            ("STRING", "mask"), ("INVOKEVIRTUAL", feature[1:-1], "addAlias", f"(Ljava/lang/String;){feature}"),
            ("PUTFIELD", self.owner, "masks", feature), ("RETURN",),
        ]

    def test_literal_field_with_alias_only(self):
        row = features.declarations({self.entry: self.code})[self.key]
        self.assertEqual(row, dict(default=False, field="demo/Settings#masks", aliases=["demo:mask"]))
        for index, change in [(6, ("GETSTATIC",)), (10, ("IFEQ",)), (17, ("POP",))]:
            code = self.code.copy()
            code[index] = change
            with self.assertRaises(ValueError):
                features.declarations({self.entry: code})

    def test_direct_versioned_feature_owner_preserves_only_base_declaration(self):
        sibling = "demo/OtherSettings"
        sibling_key = "demo:food/other"
        other = [tuple(sibling if part == self.owner else part for part in op) for op in self.code]
        other[6] = ("INT", "1")
        other[7] = ("STRING", "food/other")
        other[15] = ("STRING", "other")
        other[17] = ("PUTFIELD", sibling, "other", features.TYPE)
        methods = {self.entry: self.code, (sibling, "<init>", "()V"): other}
        base = {("class", f"{owner}.class"): "base" for owner in (self.owner, sibling)}

        def declarations(path, kind="class"):
            return features.declarations(methods, hashes=IndexedReleaseHashes(
                base | {(kind, path): "versioned"}))

        normal = features.declarations(methods, hashes=IndexedReleaseHashes(base))
        self.assertEqual(normal, features.declarations(methods))
        self.assertEqual(normal[sibling_key], dict(field=sibling + "#other", default=True,
                                                  aliases=["demo:other"]))
        for path, kind in (
            ("META-INF/versions/21/demo/Unrelated.class", "class"),
            ("META-INF/versions/21/demo/Settings$Nested.class", "class"),
            ("META-INF/versions/21x/demo/Settings.class", "class"),
            ("META-INF/versions/21/demo/Settings.class.bak", "class"),
            ("META-INF/versions/21/demo/Settings.class", "other"),
        ):
            with self.subTest(path=path, kind=kind):
                self.assertEqual(declarations(path, kind), normal)
        for version in ("9", "21", "01", "0"):
            with self.subTest(version=version):
                shadowed = declarations(f"META-INF/versions/{version}/{self.owner}.class")
                self.assertEqual(shadowed[self.key], dict(normal[self.key], versioned_owner=self.owner))
                self.assertEqual(shadowed[sibling_key], normal[sibling_key])
        marked_sibling = declarations(f"META-INF/versions/21/{sibling}.class")
        self.assertEqual(marked_sibling[self.key], normal[self.key])
        self.assertEqual(marked_sibling[sibling_key], dict(normal[sibling_key], versioned_owner=sibling))

    def test_versioned_feature_declines_before_selected_filter_write(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, jar = root / "demo", root / "demo.jar"
            name, _, local = self.write_mask(port, jar)
            rules = port / features.RULES
            result = port / port_filters.OUTPUT
            methods = {self.entry: self.code}
            base = {("class", f"{self.owner}.class"): "base"}
            parsed = features.declarations(methods, hashes=IndexedReleaseHashes(base))
            marked = features.declarations(methods, hashes=IndexedReleaseHashes(base | {
                ("class", f"META-INF/versions/21/{self.owner}.class"): "versioned"}))
            rule = dict(field=self.owner + "#masks", default=False, config="masks")
            rules.write_text(json.dumps({self.key: rule}))
            args = [str(jar), "--port", str(port), "--write"]
            release = Release(jar, normalize=False)
            with patch.object(features, "inspect", return_value=parsed):
                self.assertEqual(features.bindings(release, port), {self.key: ("config", "masks")})
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(port_filters.main(args), 0)
            prior = result.read_bytes()
            local_prior = local.read_bytes()
            rule_prior = rules.read_bytes()
            with patch.object(features, "inspect", return_value=marked):
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                    self.assertEqual(port_filters.main(args), 2)
                self.assertIn(f"review versioned feature declaration owner {self.owner}", errors.getvalue())
                self.assertEqual(result.read_bytes(), prior)
                self.assertEqual(local.read_bytes(), local_prior)
                self.assertEqual(rules.read_bytes(), rule_prior)

                # Both other binding routes must refuse the same direct owner.
                rule.pop("config")
                rule["enabled_by"] = "peer"
                rules.write_text(json.dumps({self.key: rule}))
                with self.assertRaisesRegex(ValueError, "review versioned feature declaration owner"):
                    features.bindings(release, port, {"peer": {self.key: True}})
            code = self.code.copy()
            code[6] = ("INT", "1")
            methods = {self.entry: code}
            parsed = features.declarations(methods, hashes=IndexedReleaseHashes(base))
            marked = features.declarations(methods, hashes=IndexedReleaseHashes(base | {
                ("class", f"META-INF/versions/21/{self.owner}.class"): "versioned"}))
            rule = dict(field=self.owner + "#masks", default=True)
            rules.write_text(json.dumps({self.key: rule}))
            with patch.object(features, "inspect", return_value=parsed):
                self.assertEqual(features.bindings(release, port), {self.key: None})
            with patch.object(features, "inspect", return_value=marked):
                with self.assertRaisesRegex(ValueError, "review versioned feature declaration owner"):
                    features.bindings(release, port)

    def write_mask(self, port, jar):
        name = "demo/recipe/mask.json"
        value = {"type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:stick"],
                 "result": {"id": "demo:mask"}, "fabric:load_conditions": [
                     {"condition": features.FEATURE, "feature": self.key}]}
        file = port / "resources/data" / name
        file.parent.mkdir(parents=True)
        file.write_text(json.dumps(value))
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            z.writestr(f"data/{name}", file.read_bytes())
        return name, value, file

    def test_feature_binding_requires_exact_verified_manifest_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, jar = root / "demo", root / "demo.jar"
            name, _, local = self.write_mask(port, jar)
            rules = port / features.RULES
            module = port / port_filters.OUTPUT
            rule = dict(field=self.owner + "#masks", default=False, config="masks")
            rules.write_text(json.dumps({self.key: rule}))
            bound = {self.key: ("config", "masks")}
            parsed = features.declarations({self.entry: self.code})
            original = b'{"id":"demo"}'
            args = [str(jar), "--port", str(port), "--write"]

            def archive(manifest):
                with zipfile.ZipFile(jar, "w") as file:
                    if manifest is not None:
                        file.writestr("fabric.mod.json", manifest)
                    file.writestr(f"data/{name}", local.read_bytes())

            release = Release(jar, normalize=False)
            self.assertEqual(release.hashes["other", "fabric.mod.json"], hashlib.sha256(original).hexdigest())
            with patch.object(features, "inspect", return_value=parsed):
                self.assertEqual(features.bindings(release, port), bound)
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(port_filters.main(args), 0)
            prior = module.read_bytes()
            local_prior = local.read_bytes()
            rule_prior = rules.read_bytes()

            for replacement in (b'{ "id": "demo" }',
                                b'{"id":"demo","custom":{"demo:unrelated":true}}'):
                with self.subTest(replacement=replacement):
                    archive(original)
                    digest = hashlib.sha256(jar.read_bytes()).hexdigest()

                    def change_after_inspection(path, expected=None):
                        # Substitute the independent method reader only: the old
                        # release and its literal declaration were just verified.
                        self.assertEqual(Path(path).resolve(), jar.resolve())
                        self.assertEqual(expected, digest)
                        archive(replacement)
                        return parsed

                    with patch.object(features, "inspect", side_effect=change_after_inspection):
                        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                            self.assertEqual(port_filters.main(args), 2)
                    self.assertIn("Fabric metadata differs from verified release", errors.getvalue())
                    self.assertEqual(module.read_bytes(), prior)
                    self.assertEqual(local.read_bytes(), local_prior)
                    self.assertEqual(rules.read_bytes(), rule_prior)
                    with zipfile.ZipFile(jar) as file:
                        self.assertEqual(file.read("fabric.mod.json"), replacement)
                    # The very same bytes are acceptable once they are actually
                    # part of the newly verified source, not an unrelated read.
                    with patch.object(features, "inspect", return_value=parsed):
                        self.assertEqual(features.bindings(Release(jar, normalize=False), port), bound)

            archive(None)
            self.assertEqual(features.metadata(jar, optional=True), {})
            with patch.object(features, "inspect", return_value=parsed):
                with self.assertRaisesRegex(ValueError, "verified release has no fabric.mod.json"):
                    features.bindings(Release(jar, normalize=False), port)

    def test_filter_requires_exact_override_and_staged_gate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, addon = root / "demo", root / "peer"
            jar, peer = root / "demo.jar", root / "addon.jar"
            name, value, file = self.write_mask(port, jar)
            with zipfile.ZipFile(peer, "w") as z:
                z.writestr("fabric.mod.json", json.dumps(dict(id="other", custom={self.key: True})))
            rule = dict(field="demo/Settings#masks", default=False, enabled_by="peer")
            (port / features.RULES).write_text(json.dumps({self.key: rule}))
            release = Release(jar, normalize=False)
            peers = features.peers([dict(port=port, jar=jar), dict(port=addon, jar=peer)])
            with patch.object(features, "inspect", return_value=features.declarations({self.entry: self.code})):
                selected, _ = port_filters.staged(release, port, peers=peers)
                self.assertEqual(selected[name], ("mod", "peer"))
                self.assertIn(b'if !present("peer")?', port_filters.module(selected))
                for missing in ({}, {"peer": {self.key: False}}, {**peers, "extra": {self.key: False}}):
                    with self.assertRaisesRegex(ValueError, "overrides"):
                        port_filters.staged(release, port, peers=missing)
                rule.pop("enabled_by")
                rule["config"] = "masks"
                (port / features.RULES).write_text(json.dumps({self.key: rule}))
                selected, _ = port_filters.staged(release, port, peers={})
                self.assertIn(b"if !crate::masks::enabled()", port_filters.module(selected))
                self.assertIn(b"Unknown recipe", features.scenario(release, port, self.key, ["demo"], False))
                self.assertIn(b"minecraft:crafting_table", features.scenario(release, port, self.key, ["demo"], True))
                value.pop("fabric:load_conditions")
                file.write_text(json.dumps(value))
                with self.assertRaisesRegex(ValueError, "staged conditions differ"):
                    port_filters.staged(release, port)

    def test_enabled_default_generates_a_positive_scenario(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            port, jar, out = root / "demo", root / "demo.jar", root / "play.txt"
            self.write_mask(port, jar)
            rule = dict(field="demo/Settings#masks", default=True)
            (port / features.RULES).write_text(json.dumps({self.key: rule}))
            args = ["port_features", str(jar), "--check", str(port), "--scenario", str(out),
                    "--feature", self.key]
            with patch.object(features, "inspect", return_value={self.key: rule}), \
                    patch("sys.argv", args), contextlib.redirect_stdout(io.StringIO()):
                features.main()
            self.assertIn(b"minecraft:crafting_table", out.read_bytes())
            self.assertNotIn(b"Unknown recipe", out.read_bytes())

    def test_unreviewed_and_compound_conditions_still_refused(self):
        value = {"fabric:load_conditions": [{"condition": features.FEATURE, "feature": self.key}]}
        with self.assertRaisesRegex(ValueError, "unsupported"):
            features.condition(value, {})
        value["fabric:load_conditions"].append({"condition": "fabric:all_mods_loaded", "values": ["demo"]})
        with self.assertRaisesRegex(ValueError, "unsupported"):
            features.condition(value, {self.key: ("mod", "peer")})
