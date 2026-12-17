"""Strict counts and bounded evidence for generated crafting transactions."""

import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_craft_debit as debit


class CraftDebitTest(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.registry = root / "items.json"
        self.release = SimpleNamespace(sha256="pinned", source_path=root / "source.jar")
        self.enterContext(patch.object(debit, "VANILLA", self.registry))

    def test_vanilla_and_constructor_defaults_are_different_evidence(self):
        self.registry.write_text(json.dumps({
            "milk_bucket": {"crafting_remainder": {"id": "minecraft:bucket"}},
            "wheat": {"components": {"minecraft:max_stack_size": 64}},
            "honey_bottle": {"crafting_remainder": {
                "id": "minecraft:glass_bottle", "count": 1}}
        }))
        with patch("port_native.extract", return_value=(self.release, {
                "demo:dye": {}, "demo:oil": {"crafting_remainder": "minecraft:glass_bottle"}}, {})) as read:
            report = debit.Remainders(self.release, []).expectations(
                {0: "minecraft:milk_bucket", 1: "minecraft:wheat", 2: "demo:oil", 3: "demo:dye",
                 4: "minecraft:honey_bottle"}, "minecraft:glass_bottle", 4)
        self.assertEqual(report["inventory_after"], {
            "minecraft:milk_bucket": 0, "minecraft:wheat": 0, "demo:oil": 0, "demo:dye": 0,
            "minecraft:honey_bottle": 0, "minecraft:bucket": 1, "minecraft:glass_bottle": 6})
        self.assertEqual(report["crafting_remainders"]["minecraft:wheat"],
                         {"item": None, "source": "vanilla registry"})
        self.assertEqual(report["crafting_remainders"]["demo:oil"],
                         {"item": "minecraft:glass_bottle", "source": "release constructor"})
        read.assert_called_once_with(self.release.source_path, ())

    def test_refuse_unknown_or_complex_remainders_and_changed_archive(self):
        self.registry.write_text(json.dumps({"fuel": {"crafting_remainder": {
            "id": "minecraft:bucket", "count": 2}}}))
        policy = debit.Remainders(self.release, [])
        with self.assertRaisesRegex(ValueError, "unsupported crafting remainder"):
            policy.lookup("minecraft:fuel")
        with self.assertRaisesRegex(ValueError, "review .*minecraft:stick"):
            policy.lookup("minecraft:stick")
        with patch("port_native.extract", return_value=(self.release, {}, {"demo:tool": "custom property"})):
            with self.assertRaisesRegex(ValueError, "review .*demo:tool"):
                policy.lookup("demo:tool")
        mismatch = SimpleNamespace(sha256="changed")
        with patch("port_native.extract", return_value=(mismatch, {"demo:tool": {}}, {})):
            with self.assertRaisesRegex(ValueError, "release changed"):
                debit.Remainders(self.release, []).lookup("demo:tool")

    def test_reviewer_policy_is_explicit_and_rejects_duplicate_or_invalid_ids(self):
        for rules in (["demo:tool=none", "demo:tool=minecraft:stick"],
                      ["demo:tool=\nstop"], ["demo:tool"], ["demo:tool="]):
            with self.subTest(rules=rules), self.assertRaises(ValueError):
                debit.Remainders(self.release, rules)
        report = debit.Remainders(self.release, ["demo:wand=demo:wand"]).expectations(
            {0: "demo:wand"}, "demo:crate", 1)
        self.assertEqual(report["inventory_after"], {"demo:wand": 1, "demo:crate": 1})
