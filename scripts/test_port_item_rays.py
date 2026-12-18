"""Site-specific native item-use candidates from direct class-file arguments."""

import zipfile

import port_actions
import port_hooks
import port_plan
from port_test_fixture import JavaFixture


EVENT = "net/neoforged/neoforge/event/entity/player/PlayerInteractEvent"
SOURCES = {
    "net/neoforged/bus/api/SubscribeEvent": "public @interface SubscribeEvent {}",
    EVENT: "public class PlayerInteractEvent { public static class RightClickItem {} }",
    "net/minecraft/world/entity/player/Player": "public class Player {}",
    "net/minecraft/world/level/Level": "public class Level {}",
    "net/minecraft/world/level/ClipContext": "public class ClipContext { public enum Fluid {SOURCE_ONLY, ANY} }",
    "net/minecraft/world/phys/BlockHitResult": "public class BlockHitResult {}",
    "net/minecraft/world/level/block/Block": "public class Block {}",
    "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block WATER; }",
    "net/minecraft/world/level/block/state/BlockState": """
        public class BlockState { public boolean is(net.minecraft.world.level.block.Block b) { return true; } }""",
    "net/minecraft/world/item/Items": "public class Items { public static Item STONE, PAPER; }",
    "net/minecraft/world/item/ItemStack": "public class ItemStack { public boolean is(Item i) { return true; } }",
    "net/minecraft/world/item/Item": """
        public class Item {
            public static net.minecraft.world.phys.BlockHitResult getPlayerPOVHitResult(
                net.minecraft.world.level.Level l, net.minecraft.world.entity.player.Player p,
                net.minecraft.world.level.ClipContext.Fluid f) { throw new AssertionError(); }
        }""",
    "demo/Uses": """
        import net.neoforged.bus.api.SubscribeEvent;
        import net.neoforged.neoforge.event.entity.player.PlayerInteractEvent.RightClickItem;
        import net.minecraft.world.item.*;
        import net.minecraft.world.level.ClipContext.Fluid;
        import net.minecraft.world.level.block.Blocks;
        import net.minecraft.world.level.block.state.BlockState;
        public class Uses {
            ItemStack stack;
            BlockState state;
            @SubscribeEvent void exact(RightClickItem event) {
                stack.is(Items.PAPER);
                Item.getPlayerPOVHitResult(null, null, Fluid.SOURCE_ONLY);
                state.is(Blocks.WATER);
            }
            @SubscribeEvent void repeated(RightClickItem event) {
                stack.is(Items.STONE);
                stack.is(Items.PAPER);
                Item.getPlayerPOVHitResult(null, null, Fluid.SOURCE_ONLY);
                state.is(Blocks.WATER);
            }
            @SubscribeEvent void indirect(RightClickItem event) {
                stack.is(Items.STONE);
                Fluid mode = Fluid.ANY;
                Item.getPlayerPOVHitResult(null, null, mode);
                state.is(Blocks.WATER);
            }
            @SubscribeEvent void unrelated(RightClickItem event) { stack.is(Items.STONE); }
        }"""
}


class ItemRayTest(JavaFixture):
    def test_direct_operands_narrow_only_the_matching_event_site(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "rays.jar"
        with zipfile.ZipFile(jar, "w") as out:
            out.writestr("fabric.mod.json", '{"id":"demo"}')
            out.write(self.root / "demo/Uses.class", "demo/Uses.class")
        release = port_hooks.report([dict(port=str(self.root), jar=str(jar))])["releases"][0]
        keys = {h["method"].partition("(")[0]: port_actions.key(h) for h in release["hooks"]}
        queue = dict(port_plan.item_ray_plan(release))
        self.assertNotIn(keys["unrelated"], queue)
        for name in ("repeated", "indirect"):
            self.assertEqual(queue[keys[name]]["sdk_review"], "ambiguous")
            self.assertEqual(queue[keys[name]]["item_ray"], {"ambiguous": True})
        row = queue[keys["exact"]]
        self.assertEqual(row["item_ray"], dict(fluid="SOURCE_ONLY", block="WATER", item="PAPER"))
        self.assertEqual(row["operations"], ["moddedmc:native_item_use.on_use"])
        self.assertEqual((row["activity"], row["evidence"], row["checks"]), ("unknown", "unobserved", []))
        ranked = {r["candidate"]: r["methods"] for r in port_hooks.rank([release])["candidates"]}
        self.assertEqual(ranked, {"moddedmc:native_item_use.on_use": 1, "moddedmc:interaction.on_use_item": 3})
        port_hooks.select([release], ["moddedmc:native_item_use.on_use"])
        self.assertEqual(list(release["triage"]), [keys["exact"]])
        before = port_hooks.declarations(release)
        for hook in release["hooks"]:
            hook.pop("item_ray", None)
        self.assertEqual(before, port_hooks.declarations(release))
