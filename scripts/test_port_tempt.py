"""Check that item predicates survive bytecode analysis and native goal generation."""

import json
import zipfile

import port_goals as goals
import port_goal_checks
import port_tempt
from port_test_fixture import JavaFixture
from test_port_goals import SOURCES

FORGE = "net/minecraftforge/registries/"
SOURCES_TEMPT = {
    **SOURCES,
    port_tempt.ITEM_LIKE: "public interface ItemLike {}",
    port_tempt.ITEM: "public class Item implements net.minecraft.world.level.ItemLike {}",
    port_tempt.ITEM + "s": "public class Items { public static Item BONE, f_42526_, UNKNOWN; }",
    port_tempt.FOOD[1:-1]: "public class FoodProperties {}",
    port_tempt.INGREDIENT: """public class Ingredient {
        public static Ingredient of(net.minecraft.world.level.ItemLike... items) { return null; }
    }""",
    goals.AI + "TemptGoal": """public class TemptGoal extends Goal {
        public TemptGoal(net.minecraft.world.entity.PathfinderMob owner, double speed,
                         net.minecraft.world.item.crafting.Ingredient food, boolean scare) {}
    }""",
    FORGE + "IForgeRegistry": "public interface IForgeRegistry {}",
    FORGE + "ForgeRegistries": "public class ForgeRegistries { public static IForgeRegistry ITEMS, BLOCKS; }",
    FORGE + "RegistryObject": "public class RegistryObject<T> { public T get() { return null; } }",
    FORGE + "DeferredRegister": """public class DeferredRegister<T> {
        public static <T> DeferredRegister<T> create(IForgeRegistry r, String ns) { return null; }
        public RegistryObject<T> register(String name, java.util.function.Supplier<T> factory) { return null; }
    }""",
    "demo/FoxEntity": """
        import net.minecraft.world.entity.PathfinderMob;
        import net.minecraft.world.entity.ai.goal.*;
        import net.minecraft.world.item.*;
        import net.minecraft.world.item.crafting.Ingredient;
        import net.minecraftforge.registries.*;
        import java.util.function.Supplier;
        import net.minecraft.world.food.FoodProperties;

        class Food {
            static final DeferredRegister<Item> ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, "demo");
            static final DeferredRegister<Item> BLOCKS = DeferredRegister.create(ForgeRegistries.BLOCKS, "demo");
            static final RegistryObject<Item> BAIT = ITEMS.register("morsel", () -> new Item());
            static RegistryObject<Item> MUTABLE = ITEMS.register("test", () -> new Item());
            static final RegistryObject<Item> NO_ITEM = BLOCKS.register("leaf", () -> new Item());
            static final RegistryObject<Item> TREAT = paired("fern", () -> new Item(), 4);
            static final FoodProperties SNACK = new FoodProperties();
            static final RegistryObject<Item> EDIBLE = edible("fruit", () -> new Item(), SNACK);
            static final RegistryObject<Item> SPLIT = split("branch", () -> new Item(), SNACK);
            static RegistryObject<Item> edible(String key, Supplier<Item> factory, FoodProperties food) {
                RegistryObject<Item> block = BLOCKS.register(key, factory);
                ITEMS.register(key, () -> snack(block, food));
                return block;
            }
            static RegistryObject<Item> split(String key, Supplier<Item> factory, FoodProperties food) {
                RegistryObject<Item> block = BLOCKS.register(key, factory);
                ITEMS.register("unrelated", () -> snack(block, food));
                return block;
            }
            static Item snack(RegistryObject<Item> block, FoodProperties food) { throw new AssertionError(); }
            static RegistryObject<Item> paired(String key, Supplier<Item> factory, int variant) {
                RegistryObject<Item> block = BLOCKS.register(key, factory);
                ITEMS.register(key, item(variant, block));
                return block;
            }
            static Supplier<Item> item(int variant, RegistryObject<Item> block) { throw new AssertionError(); }
        }
        class FoxEntity extends PathfinderMob {
            protected void registerGoals() {
                goalSelector.addGoal(4, new TemptGoal(this, 1.1,
                    Ingredient.of(Items.BONE, Food.BAIT.get(), Items.f_42526_, Food.TREAT.get(), Food.EDIBLE.get()), true));
            }
        }
        class Unknown extends PathfinderMob {
            protected void registerGoals() {
                goalSelector.addGoal(1, new TemptGoal(this, 1, Ingredient.of(Items.BONE, Items.UNKNOWN), false));
                goalSelector.addGoal(2, new TemptGoal(this, 1, Ingredient.of(Food.MUTABLE.get()), false));
                goalSelector.addGoal(3, new TemptGoal(this, 1, Ingredient.of(Food.NO_ITEM.get()), false));
                goalSelector.addGoal(4, new TemptGoal(this, 1, Ingredient.of(Food.SPLIT.get()), false));
            }
        }""",
}


class TemptTest(JavaFixture):
    def test_mixed_food_sources_and_unresolved_ingredients(self):
        self.compile_fixture(SOURCES_TEMPT)
        jar = self.root / "food.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.joinpath("demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
            archive.writestr("assets/demo/lang/en_us.json", '{"entity.demo.fox":"Fox"}')
        _, classes, names, _ = goals.extract(jar)
        batch, = goals.batch([{"jar": str(jar)}], with_sounds=True)["releases"]
        self.assertEqual(classes, batch["classes"])
        self.assertEqual(len(classes["demo/Unknown"]), 4)
        self.assertTrue(all("review" in row for row in classes["demo/Unknown"]))
        policy = goals.suggestions(classes, names)
        chosen = goals.select(classes, policy)
        row, = chosen["demo:fox"]
        self.assertEqual(row, {"priority": 4, "sdk": {
            "tempt": ["minecraft:bone", "demo:morsel", "minecraft:cod", "demo:fern", "demo:fruit"],
            "speed": 1.1, "can_scare": True}})
        rust = goals.module(chosen)
        self.assertIn(b'ai.add_vanilla_tempt(registry, kind, "demo:morsel", 4, 1.1, true)?;', rust)
        server = port_goal_checks.scenario("demo", policy, chosen)
        self.assertIn(b"cmd summon demo:fox ", server)
        with self.assertRaisesRegex(ValueError, "carrier"):
            port_goal_checks.client_scenario(port_goal_checks.cases(policy, chosen, client=True))
        self.assertNotIn(b"replace_goals", rust)
        policy["demo:fox"]["replace_carrier_goals"] = True
        self.assertIn(b"ai.replace_goals(registry, kind)?;", goals.module(chosen, policy))
        policy["demo:fox"]["carrier"] = "minecraft:fox"
        scenario = port_goal_checks.scenario("demo", policy, chosen)
        self.assertIn(b"weapon.offhand with demo:morsel", scenario)
        self.assertEqual(scenario.count(b"distance=..4.5"), 5)
        cases = port_goal_checks.cases(policy, chosen, client=True)
        client = port_goal_checks.client_scenario(cases).decode().splitlines()
        self.assertIn("cmd item replace entity TestClient weapon.offhand with demo:morsel", client)
        self.assertFalse(any("13.5" in line for line in client))  # A turn scares this fox.
        bounds = [json.loads(line.split(" ", 2)[2]) for line in client if line.startswith("client entity_bounds ")]
        self.assertEqual(len({b["entity"] for b in bounds}), 5)
        self.assertEqual(bounds[1]["expected"], dict(logical_type="demo:fox", carrier_type="minecraft:fox"))
        with self.assertRaisesRegex(ValueError, "temptation"):
            port_goal_checks.client_scenario({})
        classes["demo/FoxEntity"] *= 2
        policy["demo:fox"]["goals"] *= 2
        with self.assertRaisesRegex(ValueError, "distinct temptation"):
            goals.select(classes, policy)
