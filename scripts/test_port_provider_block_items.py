"""Plain dependency properties never stand in for an unproven consumer holder."""

import unittest
from types import SimpleNamespace
from unittest.mock import patch
from zipfile import ZipFile

import port_blocks
import port_effects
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
