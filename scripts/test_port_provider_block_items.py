"""Plain dependency properties never stand in for an unproven consumer holder."""

import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from zipfile import ZipFile

import port_blocks
import port_effects
import port_pack
import port_project
import port_recipes
import port_suite
from port_test_fixture import JavaFixture
from test_port_neo_block_items import fixture

PROPS = "net/minecraft/world/item/Item$Properties"


class PlainDependencyProperties(JavaFixture):
    def test_archives_require_public_fresh_helper_and_unshadowed_owner(self):
        self.compile_fixture({
            "net/minecraft/world/item/Item": """public class Item {
                public static class Properties { public Properties stacksTo(int n) { return this; } }
            }""",
            "demo/Provider": """import net.minecraft.world.item.Item.Properties;
                public class Provider {
                    public static Properties fresh() { return new Properties(); }
                    public static Properties limited() { return new Properties().stacksTo(1); }
                    public Properties instance() { return new Properties(); }
                    private static Properties hidden() { return new Properties(); }
                    public static Properties wrapper() { return fresh(); }
                    public static Properties sometimes() { return System.nanoTime() < 0 ? null : new Properties(); }
                    public static Properties caught() {
                        try { return new Properties(); } catch (RuntimeException ex) { throw ex; }
                    }
                }""",
        })
        provider, other = (self.root / (name + ".jar") for name in ("demo", "other"))
        for path in (provider, other):
            with ZipFile(path, "w") as jar:
                jar.writestr("META-INF/neoforge.mods.toml", f'[[mods]]\nmodId="{path.stem}"\n')
                jar.write(self.root / "demo/Provider.class", "demo/Provider.class")
        native = [self.root / "demo.mmc", self.root / "other.mmc"]
        java_hash = port_effects.sha256_file(provider)
        with self.assertRaisesRegex(ValueError, "missing"):
            port_effects.providers([provider], native, plain_pins=[f"demo:{java_hash}:" + "1"*64])
        for package in native:
            with ZipFile(package, "w") as archive:
                archive.writestr("mod.json", '{"id":"' + package.stem + '"}')
        native_hash = port_effects.sha256_file(native[0])
        pin = f"demo:{java_hash}:{native_hash}"
        with self.assertRaisesRegex(ValueError, "matching native"):
            port_effects.providers([provider], [])
        self.assertFalse(port_effects.providers([provider], native).plain_properties)
        with self.assertRaisesRegex(ValueError, "Java release"):
            port_effects.providers([provider], native, plain_pins=[f"demo:{'0'*64}:{native_hash}"])
        with self.assertRaisesRegex(ValueError, "native package"):
            port_effects.providers([provider], native, plain_pins=[f"demo:{java_hash}:{'0'*64}"])
        renamed = self.root / "forged.mmc"
        native[0].rename(renamed)
        with self.assertRaisesRegex(ValueError, "canonical"):
            port_effects.providers([provider], [renamed], plain_pins=[pin])
        renamed.rename(native[0])
        linked = port_effects.providers([provider], native, plain_pins=[pin])
        self.assertEqual(linked.native_pins, {"demo": native_hash})
        method, = linked.plain_properties
        self.assertEqual(method, ("demo/Provider", "fresh", f"()L{PROPS};"))
        self.assertEqual(linked.plain_properties[method]["native_sha256"], native_hash)
        self.assertFalse(port_effects.plain_property_bindings(linked, SimpleNamespace(
            hashes={("class", "demo/Provider.class"): "shadowed"})))
        self.assertFalse(port_effects.providers([provider, other], native, plain_pins=[pin]).plain_properties)
        versioned = "META-INF/versions/25/demo/Provider.class"
        self.assertFalse(port_effects.plain_property_bindings(linked, SimpleNamespace(
            hashes={("class", versioned): "alternate"})))
        with ZipFile(provider, "a") as jar:
            jar.write(self.root / "demo/Provider.class", versioned)
        java_hash = port_effects.sha256_file(provider)
        self.assertFalse(port_effects.providers(
            [provider], native, plain_pins=[f"demo:{java_hash}:{native_hash}"]).plain_properties)
        with ZipFile(native[0], "w") as archive:
            archive.writestr("mod.json", '{"id":"imposter"}')
        forged_package = port_effects.sha256_file(native[0])
        with self.assertRaisesRegex(ValueError, "named after its package ID"):
            port_effects.providers([provider], native, plain_pins=[f"demo:{java_hash}:{forged_package}"])


class PlainDependencyBlock(unittest.TestCase):
    def test_same_id_requires_an_exact_consumer_holder_and_provider_method(self):
        rows, methods, hashes, _ = fixture()
        item = rows[1]
        call = methods[item["factory"]][6][1:]
        release = SimpleNamespace(hashes={
            **hashes, **{("class", r["factory"][0] + ".class"): "fixture" for r in rows}})
        provider = {call: {"jar_sha256": "fixture"}}
        with patch("port_blocks.method_groups", return_value=iter([methods])), patch(
                "port_factories.discover", return_value=rows):
            self.assertFalse(port_blocks.provider_block_items(object(), release, provider))
        index = 5  # Literal item path in the exact toy bytecode initializer.
        methods[item["caller"]][index] = ("STRING", "crate")
        release.hashes["assets", "assets/demo/models/item/crate.json"] = "fixture"
        equal_paths = [rows[0], dict(item, path="crate")]
        for proof in ({}, {("external/ItemFactory", "other", f"()L{PROPS};"): {"jar_sha256": "fixture"}}):
            with patch("port_blocks.method_groups", return_value=iter([methods])), patch(
                    "port_factories.discover", return_value=equal_paths):
                self.assertFalse(port_blocks.provider_block_items(object(), release, proof))
        # The factory discovery is tested directly against the release classes in the holdout.
        with patch("port_blocks.method_groups", return_value=iter([methods])), patch(
                "port_factories.discover", return_value=equal_paths):
            pair, = port_blocks.provider_block_items(object(), release, provider).values()
        self.assertEqual(pair["method"], call)
        methods[item["factory"]][5] = ("CHECKCAST", "demo/Other")
        with patch("port_blocks.method_groups", return_value=iter([methods])), patch(
                "port_factories.discover", return_value=equal_paths):
            self.assertFalse(port_blocks.provider_block_items(object(), release, provider))


class PinnedDependencyStaging(unittest.TestCase):
    def test_same_identity_replacement_after_analysis_is_never_promoted(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        java, native, consumer = (root / path for path in ("demo.jar", "demo.mmc", "consumer.jar"))
        for path in (java, consumer):
            with ZipFile(path, "w") as archive:
                archive.writestr("fabric.mod.json", json.dumps({"id": path.stem}))

        def native_archive(revision):
            with ZipFile(native, "w") as archive:
                archive.writestr("mod.json", json.dumps({"id": "demo", "revision": revision}))

        native_archive(1)
        expected = port_effects.sha256_file(native)
        effects = port_effects.providers([java], [native], plain_pins=[
            f"demo:{port_effects.sha256_file(java)}:{expected}"
        ])
        releases = port_pack.catalog([{"jar": str(consumer)}], None, effects=effects)
        _, pair = releases["generated-consumer"]

        def individual(case, paths, pins):
            port_project.generate(case, pair, paths, native_pins=pins)

        def joint(case, paths, pins):
            port_pack.generate(case, releases, paths, {}, native_pins=pins)

        def run(kind, revision, paths, pins, success):
            generate = individual if kind == "single" else joint
            case = root / f"{kind}-{revision}"
            case.mkdir()
            if success:
                generate(case, paths, pins)
                staged = list(case.rglob("demo.mmc"))
                self.assertTrue(staged)
                for copy in staged:
                    self.assertEqual(copy.read_bytes(), native.read_bytes())
            else:
                with self.assertRaisesRegex(ValueError, success_messages[revision]):
                    generate(case, paths, pins)
                self.assertEqual(list(case.rglob("demo.mmc")), [])
            self.assertEqual(list(case.rglob(".pin-*")), [])

        success_messages = {"changed": "staged native package differs", "missing": "missing staged native provider"}
        for kind in ("single", "joint"):
            with self.subTest(kind=kind, revision="original"):
                run(kind, "original", [native], effects.native_pins, True)
        native_archive(2)
        self.assertNotEqual(port_effects.sha256_file(native), expected)
        for kind in ("single", "joint"):
            for revision, paths, pins, success in (
                    ("changed", [native], effects.native_pins, False),
                    ("missing", [], effects.native_pins, False),
                    ("unpinned", [native], {}, True)):
                with self.subTest(kind=kind, revision=revision):
                    run(kind, revision, paths, pins, success)

    def test_pinned_copy_keeps_existing_verified_bytes_if_recheck_fails(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        old, trial = root / "demo.mmc", root / "trial"
        trial.mkdir()
        with ZipFile(old, "w") as archive:
            archive.writestr("mod.json", '{"id":"demo"}')
        staged = trial / old.name
        expected = port_effects.sha256_file(old)
        port_recipes.copy_dependency(old, staged, expected)
        with ZipFile(old, "a") as archive:
            archive.writestr("notes.txt", "updated release")
        with self.assertRaisesRegex(ValueError, "staged native package differs"):
            port_recipes.copy_dependency(old, staged, expected)
        self.assertEqual(port_effects.sha256_file(staged), expected)

    def test_staged_drift_prevents_native_verifier_launch(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        jar, mods = root / "release.jar", root / "mods"
        mods.mkdir()
        with ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"consumer"}')
        staged = mods / "demo.mmc"
        with ZipFile(staged, "w") as archive:
            archive.writestr("mod.json", '{"id":"demo"}')
        pins = {"demo": port_effects.sha256_file(staged)}
        trial = port_project.Trial(["consumer"], {}, {}, native_pins=pins)
        report = dict(package="consumer", jar=str(jar), sha256=port_effects.sha256_file(jar), dependencies=pins)
        with ZipFile(staged, "a") as archive:
            archive.writestr("notes.txt", "updated release")
        with patch("port_suite.select_assets"), patch("port_trial.build_and_run") as launch:
            with self.assertRaisesRegex(ValueError, "staged native package differs"):
                port_suite.verify(root, report, trial, SimpleNamespace(asset_jar=[]))
            launch.assert_not_called()
