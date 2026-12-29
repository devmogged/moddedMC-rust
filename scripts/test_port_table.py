"""Finite registration loops are all-or-nothing, including late supplier failures."""

import json
import unittest
import zipfile
from unittest.mock import patch

import port_blocks
import port_jar
import port_table_blocks as families
from port_classfile import IndexedReleaseHashes
from port_table import Table
from port_test_fixture import JavaFixture


class FamilyLoop(JavaFixture):
    def test_live_entry_point_enum_overrides_pairing_and_unknown_values(self):
        self.compile_fixture({
            "net/neoforged/fml/common/Mod": """
                @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
                public @interface Mod { String value(); }
            """,
            "fuzs/puzzleslib/api/core/v1/ModConstructor": """
                public interface ModConstructor {
                    static void construct(String id, java.util.function.Supplier<ModConstructor> f) {
                        throw new AssertionError();
                    }
                    void onConstructMod();
                }
            """,
            "net/minecraft/core/Holder": "public interface Holder<T> { interface Reference<T> extends Holder<T> {} }",
            "net/minecraft/world/level/block/state/BlockBehaviour": """
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties ofFullCopy(BlockBehaviour block) { throw new AssertionError(); }
                        public Properties strength(float h, float r) { throw new AssertionError(); }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties properties) {}
                }
            """,
            "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block STONE; }",
            families.PUZZLES: """
                import net.minecraft.core.Holder;
                import net.minecraft.world.level.block.Block;
                public interface RegistryManager {
                    static RegistryManager from(String id) { throw new AssertionError(); }
                    Holder.Reference<Block> registerBlock(String id, java.util.function.Supplier<Block> f);
                    Holder.Reference<Object> registerBlockItem(Holder<Block> block);
                }
            """,
            "demo/Loader": """
                import fuzs.puzzleslib.api.core.v1.ModConstructor;
                import fuzs.puzzleslib.api.init.v3.registry.RegistryManager;
                import net.minecraft.world.level.block.*;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                @net.neoforged.fml.common.Mod("demo")
                public class Loader {
                    public Loader() { ModConstructor.construct("demo", Init::new); }
                }
                class Init implements ModConstructor {
                    public void onConstructMod() { Registry.register(); }
                }
                enum Tone {
                    WARM, SKIP { boolean enabled() { return false; } }, COOL;
                    boolean enabled() { return true; }
                    String path() { return "%s_tile".formatted(name().toLowerCase(java.util.Locale.ROOT)); }
                }
                class Registry {
                    static final RegistryManager REG = RegistryManager.from("demo");
                    static void register() {
                        for (Tone t : Tone.values()) {
                            if (!t.enabled()) continue;
                            var holder = REG.registerBlock(t.path(), () -> new Block(
                                Properties.ofFullCopy(Blocks.STONE).strength(t == Tone.WARM ? 2.5f : 1.0f, 4.0f)));
                            REG.registerBlockItem(holder);
                        }
                    }
                }
            """,
        })
        path = self.root / "loop.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for entry in (self.root / "demo").glob("*.class"):
                jar.write(entry, "demo/" + entry.name)
            labels = {}
            for name in ("warm_tile", "cool_tile"):
                labels["block.demo." + name] = name
                for kind in ("block", "item"):
                    jar.writestr(f"assets/demo/models/{kind}/{name}.json", "{}")
                jar.writestr(f"assets/demo/blockstates/{name}.json",
                             json.dumps({"variants": {"": {"model": f"demo:block/{name}"}}}))
                pool = {"rolls": 1, "entries": [{"type": "minecraft:item", "name": "demo:" + name}]}
                jar.writestr(f"data/demo/loot_table/blocks/{name}.json",
                             json.dumps({"type": "minecraft:block", "pools": [pool]}))
            jar.writestr("assets/demo/lang/en_us.json", json.dumps(labels))
        reg = port_blocks.BlockRegistrations()
        release = port_jar.Release(path, reg)
        methods = families.index(release)
        stone = dict(template="minecraft:stone", hardness=1.5, resistance=6.0, sound="minecraft:stone", tool=True)
        self.enterContext(patch("port_blocks.templates", return_value=({"STONE": stone}, {})))
        self.enterContext(patch("port_table_blocks.index", return_value=methods))
        blocks, skipped = port_blocks.analyze(reg, {}, release)
        self.assertEqual(skipped, {})
        self.assertEqual(list(blocks), ["demo:warm_tile", "demo:cool_tile"])
        self.assertEqual([row["hardness"] for row in blocks.values()], [2.5, 1.0])
        self.assertEqual(stone["hardness"], 1.5)

        baseline = families.families(reg, release)
        base_hashes = dict(release.hashes)
        def indexed_members(extra):
            return IndexedReleaseHashes(base_hashes | dict(extra))

        for path, kind in (
            ("META-INF/versions/21/demo/Unrelated.class", "class"),
            ("META-INF/versions/21/demo/Loader$Nested.class", "class"),
            ("META-INF/versions/21x/demo/Loader.class", "class"),
            ("META-INF/versions/21/demo/Loader.class.bak", "class"),
            ("META-INF/versions/21/demo/Loader.class", "other"),
        ):
            with self.subTest(path=path, kind=kind), patch.object(
                    release, "hashes", indexed_members([((kind, path), "shadow")])):
                self.assertEqual(families.families(reg, release), baseline)
        for owner in ("demo/Loader", "demo/Init", "demo/Registry"):
            for version in ("9", "21", "01", "0"):
                with self.subTest(owner=owner, version=version), patch.object(
                        release, "hashes", indexed_members([(
                            ("class", f"META-INF/versions/{version}/{owner}.class"), "shadow")])):
                    rejected, review = families.families(reg, release)
                    self.assertEqual(rejected, {})
                    self.assertEqual(review, {"demo:<registry>":
                        "versioned shadow of direct registry entry owner: " + owner})
        both = [(("class", f"META-INF/versions/21/{owner}.class"), "shadow")
                for owner in ("demo/Loader", "demo/Registry")]
        with patch.object(release, "hashes", indexed_members(both)):
            self.assertEqual(families.families(reg, release), ({}, {"demo:<registry>":
                "versioned shadow of direct registry entry owner: demo/Loader, demo/Registry"}))

        root = "demo/Registry", "register", "()V"
        body = methods[root]
        pair = body.index(families.PAIR)
        with patch.dict(methods, {root: body[:pair] + [("POP",), ("ACONST_NULL",)] + body[pair+1:]}):
            with self.assertRaises(ValueError):
                families.BlockTable(methods, "demo").family(root)
        # The first row may be ready before a later supplier hits an unknown call.
        factory = tuple(blocks["demo:warm_tile"]["factory"])
        late = [("?",) if op == ("FLOAT", "1.0") else op for op in methods[factory]]
        with patch.dict(methods, {factory: late}):
            rejected, issues = families.families(reg, release)
            self.assertFalse(rejected)
            self.assertIn("demo:<registry>", issues)
        with patch.dict(methods, {("demo/Loader", "<type>", "java/lang/Object"): []}):
            self.assertEqual(families.families(reg, release), ({}, {}))
        duplicate = {("demo/Second", name, desc): body for (owner, name, desc), body in methods.items()
                     if owner == "demo/Loader"}
        with patch.dict(methods, duplicate):
            self.assertEqual(families.families(reg, release), ({}, {"demo:<registry>": "ambiguous registry entry point"}))
            with patch.object(release, "hashes", indexed_members(both)):
                self.assertEqual(families.families(reg, release),
                                 ({}, {"demo:<registry>": "ambiguous registry entry point"}))


class Limits(unittest.TestCase):
    def test_bad_tables_are_bounded(self):
        key = "demo/Registry", "loop", "()V"
        table = Table({key: [("STATIC",), ("GOTO", "0")]})
        table.steps = 5
        with self.assertRaisesRegex(ValueError, "instruction limit"):
            table.method(key, [])
        with self.assertRaisesRegex(ValueError, "class hierarchy"):
            Table({("a", "<type>", "b"): [], ("b", "<type>", "a"): []}).initialize("a")
        with self.assertRaisesRegex(ValueError, "size limit"):
            Table({key: [("STATIC",), ("INT", "999999"), ("ARRAY", "a")]}).method(key, [])
        with self.assertRaises(ValueError):
            Table({("java/util/List", "<type>", "java/lang/Object"): []})
