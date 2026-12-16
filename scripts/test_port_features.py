"""Keep recipe switches tied to declarations and the matching Fabric pack."""

import contextlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_features as features
import port_filters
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
