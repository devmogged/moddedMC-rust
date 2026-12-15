"""Synthetic releases exercise the bytecode reader, project and update guard together."""

import json
import zipfile

import port_crops
import port_native
import port_project
import port_sync
from port_test_fixture import JavaFixture


SOURCES = {
    "net/minecraft/world/level/ItemLike": "public interface ItemLike {}",
    "net/minecraft/world/item/Item": """
        public class Item implements net.minecraft.world.level.ItemLike {
            public static class Properties {}
            public Item(Properties p) {}
        }
    """,
    "net/minecraft/world/item/ItemNameBlockItem": """
        public class ItemNameBlockItem extends Item {
            public ItemNameBlockItem(net.minecraft.world.level.block.Block b, Properties p) { super(p); }
        }
    """,
    "net/minecraft/world/level/block/state/BlockBehaviour": """
        public class BlockBehaviour {
            public static class Properties {
                public static Properties ofFullCopy(BlockBehaviour b) { throw new AssertionError(); }
            }
        }
    """,
    "net/minecraft/world/level/block/Block": """
        public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {}
    """,
    "net/minecraft/world/level/block/CropBlock": """
        public class CropBlock extends Block { public CropBlock(Properties p) {} }
    """,
    "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block WHEAT; }",
    "net/neoforged/neoforge/registries/DeferredRegister": """
        import java.util.function.Supplier;
        public class DeferredRegister {
            public static Items createItems(String id) { throw new AssertionError(); }
            public static Blocks createBlocks(String id) { throw new AssertionError(); }
            public static class Items {
                public Supplier<net.minecraft.world.item.Item> register(
                        String id, Supplier<net.minecraft.world.item.Item> f) { throw new AssertionError(); }
            }
            public static class Blocks {
                public Supplier<net.minecraft.world.level.block.Block> register(
                        String id, Supplier<net.minecraft.world.level.block.Block> f) { throw new AssertionError(); }
            }
        }
    """,
    "sample/Plants": """
        import java.util.function.Supplier;
        import net.minecraft.world.item.*;
        import net.minecraft.world.level.ItemLike;
        import net.minecraft.world.level.block.*;
        import net.neoforged.neoforge.registries.DeferredRegister;
        public class Plants {
            static final DeferredRegister.Items ITEMS = DeferredRegister.createItems("sample");
            static final DeferredRegister.Blocks BLOCKS = DeferredRegister.createBlocks("sample");
            static final Supplier<Block> ROOTS = BLOCKS.register("roots",
                () -> new Roots(Block.Properties.ofFullCopy(Blocks.WHEAT)));
            static final Supplier<Block> OTHER = BLOCKS.register("other",
                () -> new Other(Block.Properties.ofFullCopy(Blocks.WHEAT)));
            static final Supplier<Item> ROOT = ITEMS.register("root",
                () -> new ItemNameBlockItem(ROOTS.get(), new Item.Properties()));
            static class Roots extends CropBlock {
                Roots(Properties p) { super(p); }
                ItemLike getBaseSeedId() { return ROOT.get(); }
            }
            static class Other extends CropBlock {
                Other(Properties p) { super(p); }
                ItemLike getBaseSeedId() { return ROOT.get(); }
                boolean useWithoutItem(int age) { return age > 4; }
            }
        }
    """,
}


def loot():
    seed = dict(type="minecraft:item", name="sample:root")
    mature = dict(condition="minecraft:block_state_property", block="sample:roots", properties={"age": "7"})
    fortune = dict(function="minecraft:apply_bonus", enchantment="minecraft:fortune",
                   formula="minecraft:binomial_with_bonus_count", parameters=dict(extra=3, probability=0.5714286))
    return dict(type="minecraft:block", functions=[dict(function="minecraft:explosion_decay")],
                pools=[dict(rolls=1, entries=[seed]),
                       dict(rolls=1, conditions=[mature], entries=[dict(seed, functions=[fortune])])])


class CropTest(JavaFixture):
    def test_link_seed_both_ways_and_reject_overridden_harvest_or_drift(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "plants.jar"
        with zipfile.ZipFile(jar, "w") as out:
            for path in self.root.rglob("*.class"):
                out.write(path, path.relative_to(self.root).as_posix())
            out.writestr("assets/sample/lang/en_us.json", '{"item.sample.root":"Root"}')
            out.writestr("assets/sample/models/item/root.json", "{}")
            out.writestr("assets/sample/models/block/root.json", "{}")
            variants = {f"age={age}": {"model": "sample:block/root"} for age in range(8)}
            out.writestr("assets/sample/blockstates/roots.json", json.dumps(dict(variants=variants)))
            out.writestr("data/sample/loot_table/blocks/roots.json", json.dumps(loot()))
        pair, = port_native.release_pairs([dict(jar=str(jar))], ("items", "blocks", "crops"))
        _, release, declarations, _ = pair
        crops, skips = declarations["crops"]
        self.assertEqual(crops["sample:roots"]["drops"], {"sample:root": [2, 5]})
        self.assertIn("useWithoutItem", skips["sample:other"])
        report, trial = port_project.generate(self.root, pair, [])
        self.assertIn("sample/loot_table/blocks/roots.json", trial.resources)
        files, lock = port_sync.snapshot(self.root, report)
        self.assertIn(b'release_crops::register(registry)', files["src/lib.rs"])
        self.assertIn(b'("age=7", "sample:block/root", 16.0)', files[port_crops.OUTPUT])
        self.assertIn(b"if block 4 152 3 sample:roots[age=7]", files["tests/release.txt"])
        for changed in ({}, {"sample:roots": ["sample:root", 5]}, {"sample:roots": ["sample:bulb", 7]}):
            with self.assertRaisesRegex(ValueError, "crop states or seed"):
                port_sync.compatible(lock, dict(lock, crops=changed), None)
        release.data["sample/loot_table/blocks/roots.json"][0]["pools"][1]["conditions"][0]["properties"]["age"] = "5"
        with self.assertRaisesRegex(ValueError, "custom crop loot pool"):
            port_crops.harvest(release, "sample:roots", "sample:root", 7)
