"""Exercise the shared bytecode reader on real branches and loader event method references."""

import json
import unittest
import zipfile

import port_blocks
import port_goals
import port_spawns
from port_test_fixture import JavaFixture
from test_port_entities import ENTITY, NEO, SOURCES

WORLD = "net/minecraft/world/level/"
EVENT = NEO + "event/entity/RegisterSpawnPlacementsEvent"

FIXTURE = {
    **SOURCES,
    "net/minecraft/core/BlockPos": "public class BlockPos { public int getY() { return 0; } }",
    "net/minecraft/util/RandomSource": "public interface RandomSource { int nextInt(int n); }",
    "net/minecraft/tags/TagKey": "public class TagKey {}",
    "net/minecraft/tags/FluidTags": "public class FluidTags { public static TagKey WATER; }",
    WORLD + "material/FluidState": """public class FluidState {
        public boolean is(net.minecraft.tags.TagKey tag) { return false; }
    }""",
    WORLD + "ServerLevelAccessor": """public interface ServerLevelAccessor {
        net.minecraft.world.level.material.FluidState getFluidState(net.minecraft.core.BlockPos pos);
        int getSeaLevel();
    }""",
    WORLD + "levelgen/Heightmap": "public class Heightmap { public enum Types { MOTION_BLOCKING_NO_LEAVES } }",
    ENTITY + "MobSpawnType": "public enum MobSpawnType { NATURAL }",
    ENTITY + "SpawnPlacementType": "public interface SpawnPlacementType {}",
    ENTITY + "SpawnPlacementTypes": """public class SpawnPlacementTypes {
        public static SpawnPlacementType ON_GROUND, IN_WATER;
    }""",
    ENTITY + "SpawnPlacements": """public class SpawnPlacements {
        public interface SpawnPredicate {
            boolean test(EntityType type, net.minecraft.world.level.ServerLevelAccessor level, MobSpawnType reason,
                         net.minecraft.core.BlockPos pos, net.minecraft.util.RandomSource random);
        }
    }""",
    ENTITY + "monster/Monster": """import net.minecraft.world.entity.*;
        public class Monster {
            public static boolean checkMonsterSpawnRules(EntityType type, net.minecraft.world.level.ServerLevelAccessor level,
                    MobSpawnType reason, net.minecraft.core.BlockPos pos, net.minecraft.util.RandomSource random) {
                return false;
            }
        }""",
    EVENT: """import net.minecraft.world.entity.*;
        public class RegisterSpawnPlacementsEvent {
            public enum Operation { REPLACE }
            public void register(EntityType type, SpawnPlacementType place, net.minecraft.world.level.levelgen.Heightmap.Types map,
                                 SpawnPlacements.SpawnPredicate rule, Operation mode) {}
        }""",
    "demo/Events": """import net.minecraft.world.entity.*;
        import net.minecraft.world.entity.monster.Monster;
        import net.minecraft.world.level.ServerLevelAccessor;
        import net.minecraft.world.level.levelgen.Heightmap;
        import net.minecraft.core.BlockPos;
        import net.minecraft.util.RandomSource;
        import net.minecraft.tags.FluidTags;
        import net.neoforged.neoforge.event.entity.RegisterSpawnPlacementsEvent;
        public class Events extends Monster {
            static boolean swim(EntityType type, ServerLevelAccessor level, MobSpawnType reason, BlockPos pos, RandomSource rand) {
                return level.getFluidState(pos).is(FluidTags.WATER) && pos.getY() < level.getSeaLevel() - 19;
            }
            static boolean dark(EntityType type, ServerLevelAccessor level, MobSpawnType reason, BlockPos pos, RandomSource rand) {
                return checkMonsterSpawnRules(type, level, reason, pos, rand) && rand.nextInt(7) == 0;
            }
            static void placements(RegisterSpawnPlacementsEvent event) {
                event.register(Release.FIRST.get(), SpawnPlacementTypes.IN_WATER, Heightmap.Types.MOTION_BLOCKING_NO_LEAVES,
                               Events::swim, RegisterSpawnPlacementsEvent.Operation.REPLACE);
                event.register(Release.SECOND.get(), SpawnPlacementTypes.ON_GROUND, Heightmap.Types.MOTION_BLOCKING_NO_LEAVES,
                               Events::dark, RegisterSpawnPlacementsEvent.Operation.REPLACE);
            }
        }""",
}


class BlockSupportTest(unittest.TestCase):
    OWNER = "demo/Carpet"
    POS = "net/minecraft/core/BlockPos"
    READER = WORLD + "LevelReader"
    STATE = WORLD + "block/state/BlockState"
    SIGNATURE = (OWNER, "canSurvive", f"(L{STATE};L{READER};L{POS};)Z")

    def resolve(self, ops):
        return port_blocks.block_support_rule({self.SIGNATURE: ops}, self.SIGNATURE)

    def test_non_air_below_requires_the_actual_negated_query(self):
        ops = [("INSTANCE",), ("LOAD", "2"), ("LOAD", "3"),
               ("INVOKEVIRTUAL", self.POS, "below", f"()L{self.POS};"),
               ("INVOKEINTERFACE", self.READER, "isEmptyBlock", f"(L{self.POS};)Z"),
               ("IFNE", "7"), ("INT", "1"), ("GOTO", "8"), ("INT", "0"), ("IRETURN",)]
        self.assertEqual(self.resolve(ops), "BelowNonAir")
        self.assertIsNone(self.resolve([*ops[:5], ("IFEQ", "7"), *ops[6:]]))
        self.assertIsNone(self.resolve([*ops[:5], ("IFNE", "6"), *ops[6:]]))

    def test_center_is_not_full_face_and_uses_the_same_cell(self):
        s, r, p = self.STATE, self.READER, self.POS
        d, t = "net/minecraft/core/Direction", WORLD + "block/SupportType"
        ops = [("INSTANCE",), ("LOAD", "3"), ("INVOKEVIRTUAL", p, "m_7495_", f"()L{p};"), ("STORE", "7"),
               ("LOAD", "2"), ("LOAD", "7"), ("INVOKEINTERFACE", r, "m_8055_", f"(L{p};)L{s};"),
               ("STORE", "9"), ("LOAD", "9"), ("LOAD", "2"), ("LOAD", "7"),
               ("GETSTATIC", d, "UP", f"L{d};"), ("GETSTATIC", t, "CENTER", f"L{t};"),
               ("INVOKEVIRTUAL", s, "m_60659_", f"(L{WORLD}BlockGetter;L{p};L{d};L{t};)Z"),
               ("IRETURN",)]
        self.assertEqual(self.resolve(ops), "BelowCenter")
        self.assertEqual(self.resolve([*ops[:12], ("GETSTATIC", t, "FULL", f"L{t};"), *ops[13:]]),
                         "BelowSturdy")
        self.assertIsNone(self.resolve([*ops[:10], ("LOAD", "3"), *ops[11:]]))


class PlacementTest(JavaFixture):
    def jar(self, name, events):
        self.compile_fixture({**FIXTURE, "demo/Events": events})
        jar = self.root / (name + ".jar")
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
            for mob, biomes in (("songbird", "demo:bay"), ("rare", ["demo:hill", "demo:mountain"])):
                row = dict(type="demo:" + mob, weight=17, minCount=2, maxCount=4)
                data = dict(type="neoforge:add_spawns", biomes=biomes, spawners=row if mob == "rare" else [row])
                archive.writestr("data/demo/neoforge/biome_modifier/" + mob + ".json", json.dumps(data))
        return jar

    def test_field_identity_predicate_branches_and_release_drift(self):
        source = FIXTURE["demo/Events"]
        old = self.jar("original", source)
        new = self.jar("changed", source.replace("< level", "<= level").replace("== 0", "!= 0"))
        pair = {"port": str(self.root), "jar": str(new), "against": str(old)}
        report = port_goals.batch([pair], with_sounds=True)["releases"][0]["spawns"]
        self.assertEqual(report["suggestions"], {})
        self.assertEqual(report["changed"], ["demo:rare", "demo:songbird"])
        with self.assertRaisesRegex(ValueError, "custom spawn roll"):
            port_spawns.resolve({"demo:rare": {"from_release": True}}, report)
        release, report = port_spawns.scan(old, None)
        chosen = port_spawns.resolve({key: {"from_release": True} for key in ("demo:rare", "demo:songbird")}, report)
        self.assertEqual(chosen["demo:rare"]["one_in"], 7)
        self.assertEqual(chosen["demo:songbird"]["below_sea_level"], 19)
        self.assertEqual(report["placements"]["demo:rare"][0]["predicate"][0:2], ("demo/Events", "dark"))
        pools, _ = port_spawns.extract(release, chosen, report["categories"])
        self.assertEqual(len(pools), 3)
        self.assertEqual(pools["demo:mountain", "creature", "demo:rare"], (17, 2, 4))
        rust = port_spawns.module(pools, chosen).decode()
        self.assertLess(rust.index("world.monster_spawn_dark"), rust.index("world.random_int(7)"))
        self.assertIn("level.saturating_sub(19)", rust)
