"""Exercise actual class files, tag ownership and the guarded module updater."""

import io
import json
import zipfile
from contextlib import redirect_stdout
from unittest.mock import patch

import port_checks
import port_diet_checks
import port_diets
import port_entity_bindings
import port_goals
import port_jar
import port_modules
import port_native
import port_plan
import port_tempt
from port_test_fixture import JavaFixture
from test_port_entities import SOURCES as ENTITY_SOURCES, ENTITY
from test_port_tempt import SOURCES_TEMPT

REGISTRY = "net/minecraft/core/registries/Registries"
RESOURCE = "net/minecraft/resources/ResourceLocation"
BLOCK = "net/minecraft/world/level/block/Block"
SOURCES = {
    **{k: v for k, v in SOURCES_TEMPT.items() if not k.startswith("demo/")},
    **ENTITY_SOURCES,
    ENTITY + "Mob": ENTITY_SOURCES[ENTITY + "Mob"].replace("public class Mob {", """public class Mob {
        public net.minecraft.world.entity.ai.goal.GoalSelector goalSelector;
        public void heal(float amount) {}
    """),
    ENTITY + "item/ItemEntity": "public class ItemEntity {}",
    ENTITY + "EntityType": ENTITY_SOURCES[ENTITY + "EntityType"].replace("public Builder fireImmune",
        "public Builder immuneTo(net.minecraft.world.level.block.Block... blocks) { return this; } public Builder fireImmune"),
    BLOCK: "public class Block {}",
    BLOCK + "s": "public class Blocks { public static Block SNOW; }",
    REGISTRY: ENTITY_SOURCES[REGISTRY].replace("ENTITY_TYPE,", "ITEM, BLOCK, ENTITY_TYPE,"),
    RESOURCE: "public class ResourceLocation { public ResourceLocation(String ns, String path) {} }",
    "net/minecraft/tags/TagKey": """import net.minecraft.resources.*;
        public class TagKey { public static TagKey create(ResourceKey key, ResourceLocation id) { return null; } }""",
    port_diets.STACK: "public class ItemStack { public boolean is(net.minecraft.tags.TagKey t) { return false; } }",
    port_tempt.INGREDIENT: """import net.minecraft.tags.TagKey;
        public class Ingredient {
            public static class TagValue { public TagValue(TagKey t) {} }
            public static Ingredient of(TagKey tag) { return null; }
            public static Ingredient of(net.minecraft.world.level.ItemLike... items) { return null; }
            public static Ingredient fromValues(java.util.stream.Stream<TagValue> entries) { return null; }
        }""",
    "demo/Tags": """import net.minecraft.tags.TagKey;
        import net.minecraft.resources.ResourceLocation;
        import net.minecraft.core.registries.Registries;
        import net.minecraft.world.item.crafting.Ingredient;
        class Tags {
            static final TagKey FOOD = item("fruit"), OTHER = item("nectar"), WRONG = block("fruit");
            static TagKey MUTABLE = item("fruit");
            static TagKey item(String path) {
                return TagKey.create(Registries.ITEM, new ResourceLocation("demo", path));
            }
            static TagKey block(String path) {
                return TagKey.create(Registries.BLOCK, new ResourceLocation("demo", path));
            }
            static final Ingredient BAIT = Ingredient.fromValues(java.util.stream.Stream.of(
                new Ingredient.TagValue(OTHER), new Ingredient.TagValue(FOOD)));
        }""",
    "demo/Release": ENTITY_SOURCES["demo/Release"].replace("class Finch extends Mob {", """
        import net.minecraft.world.entity.ai.goal.*;
        import net.minecraft.world.entity.item.ItemEntity;
        import net.minecraft.world.item.crafting.Ingredient;
        import net.minecraft.world.item.ItemStack;
        class Unsafe extends PathfinderMob {
            boolean isFood(ItemStack s) { return s.is(Tags.WRONG); }
            void registerGoals() {
                goalSelector.addGoal(4, new TemptGoal(this, 1, Ingredient.of(Tags.FOOD), true));
                goalSelector.addGoal(5, new TemptGoal(this, 1, Ingredient.of(Tags.OTHER), false));
            }
        }
        class Guarded extends PathfinderMob {
            boolean isFood(ItemStack s) { return s != null && s.is(Tags.FOOD); }
            boolean canTargetItem(ItemStack s) { return s != null && s.is(Tags.OTHER); }
            void onGetItem(ItemEntity e) { heal(10f); heal(5f); }
            void registerGoals() {
                goalSelector.addGoal(1, new TemptGoal(this, 1, Ingredient.of(Tags.MUTABLE), true));
            }
        }
        class Finch extends PathfinderMob {
            boolean isFood(ItemStack s) { return s.is(Tags.FOOD); }
            boolean canTargetItem(ItemStack s) { return s.is(Tags.OTHER); }
            void onGetItem(ItemEntity e) { heal(3.5f); }
            void registerGoals() {
                goalSelector.addGoal(3, new TemptGoal(this, 1.25, Tags.BAIT, false));
            }
        """).replace('.build("rare")', '.immuneTo(net.minecraft.world.level.block.Blocks.SNOW).build("rare")'),
}


class DietTest(JavaFixture):
    def jar(self, name, member="apple"):
        path = self.root / (name + ".jar")
        with zipfile.ZipFile(path, "w") as jar:
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, "demo/" + file.name)
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            jar.writestr("data/demo/tags/items/fruit.json", '{"values":["#demo:local"]}')
            jar.writestr("data/demo/tags/items/local.json", json.dumps({"values": ["minecraft:" + member]}))
            jar.writestr("assets/demo/lang/en_us.json", '{"entity.demo.unsafe":"Unsafe"}')
        return str(path)

    def test_taming_roll_precedes_feeding_and_requires_the_complete_branch(self):
        action = """
            InteractionResult mobInteract(Player player, InteractionHand hand) {
                var held = player.getItemInHand(hand);
                if (held.is(Items.BONE) && !isTame()) {
                    usePlayerItem(player, hand, held);
                    if (getRandom().nextInt(5) == 0) {
                        tame(player);
                        level().broadcastEntityEvent(this, (byte) 7);
                    } else level().broadcastEntityEvent(this, (byte) 6);
                    return InteractionResult.SUCCESS;
                }
                return InteractionResult.PASS;
            }
        """
        self.compile_fixture({
            **SOURCES,
            "net/minecraft/world/InteractionHand": "public class InteractionHand {}",
            "net/minecraft/world/InteractionResult": "public enum InteractionResult { SUCCESS, PASS }",
            "net/minecraft/util/RandomSource": "public interface RandomSource { int nextInt(int bound); }",
            "net/minecraft/world/level/Level": """public class Level {
                public void broadcastEntityEvent(net.minecraft.world.entity.Entity e, byte b) {}
            }""",
            ENTITY + "Entity": "public interface Entity {}",
            ENTITY + "player/Player": """public class Player {
                public net.minecraft.world.item.ItemStack getItemInHand(net.minecraft.world.InteractionHand h) { return null; }
            }""",
            ENTITY + "TamableAnimal": """import net.minecraft.world.entity.player.Player;
                public class TamableAnimal extends PathfinderMob implements Entity {
                    public boolean isTame() { return false; }
                    public void usePlayerItem(Player p, net.minecraft.world.InteractionHand h, net.minecraft.world.item.ItemStack s) {}
                    public void tame(Player p) {}
                    public net.minecraft.util.RandomSource getRandom() { return null; }
                    public net.minecraft.world.level.Level level() { return null; }
                }""",
            port_diets.STACK: """public class ItemStack {
                public boolean is(net.minecraft.tags.TagKey t) { return false; }
                public boolean is(Item i) { return false; }
            }""",
            "demo/Release": SOURCES["demo/Release"].replace("import net.minecraft.world.item.ItemStack;", """
                import net.minecraft.world.*;
                import net.minecraft.world.entity.player.Player;
                import net.minecraft.world.item.*;
                class Reverse extends TamableAnimal { """ + action.replace("== 0", "!= 0") + """ }
                class Custom extends TamableAnimal { public void tame(Player p) {} """ + action + " }")
                .replace("class Finch extends PathfinderMob {", "class Finch extends TamableAnimal {" + action)
                .replace("return s.is(Tags.FOOD);", "return s.is(Items.BONE);"),
        })
        jar = self.jar("pet")
        row, = port_goals.batch([dict(jar=jar)], with_sounds=True)["releases"]
        report = row["diets"]
        for name in ("Reverse", "Custom"):
            self.assertIn("review", report["unbound"]["demo/" + name]["taming"])
        chosen = port_diets.select(report, {"demo:songbird": {"class": "demo/Finch", "use": ["food", "taming"]}})
        self.assertIn(b'("demo:songbird", "minecraft:bone") => Some(5)', port_diets.module(chosen))
        example = dict(carrier="minecraft:cat", feed="minecraft:bone", reject="minecraft:paper")
        cases = port_diet_checks.select({"demo:songbird": example}, chosen, port_jar.Release(jar))
        commands = port_diet_checks.scenario("demo", cases).decode()
        self.assertLess(commands.index("Found 1 matching item"), commands.index("{Owner:"))
        self.assertLess(commands.index("{Owner:"), commands.index("[1-6][0-9][0-9]"))

    def test_short_circuit_food_requires_exact_branch_targets_and_vanilla_taming(self):
        self.compile_fixture({
            **SOURCES,
            port_diets.STACK: """public class ItemStack {
                public boolean is(net.minecraft.tags.TagKey t) { return false; }
                public boolean is(Item i) { return false; }
                public Item getItem() { return null; }
            }""",
            ENTITY + "TamableAnimal": """public class TamableAnimal extends PathfinderMob {
                public boolean isTame() { return false; }
            }""",
            "demo/Release": SOURCES["demo/Release"].replace("class Finch extends PathfinderMob {", """
                class Gated extends TamableAnimal {
                    boolean isFood(ItemStack s) {
                        var unused = s.getItem();
                        return s.is(Tags.FOOD) && isTame();
                    }
                }
                class Redirected extends TamableAnimal {
                    public boolean isTame() { return true; }
                    boolean isFood(ItemStack s) { return isTame() && s.is(Tags.FOOD); }
                }
                class Bypass extends TamableAnimal {
                    boolean isFood(ItemStack s) {
                        return s.is(Items.BONE) || s.is(Items.f_42526_) && isTame();
                    }
                }
                class Direct extends PathfinderMob {
                    boolean isFood(ItemStack s) { return s.getItem() == Items.BONE; }
                }
                class Finch extends TamableAnimal {
            """).replace("import net.minecraft.world.item.ItemStack;", "import net.minecraft.world.item.*;")
               .replace("return s.is(Tags.FOOD);",
                        "return isTame() && (s.is(Items.BONE) || s.is(Items.f_42526_));"),
        })
        jar = self.jar("choices")
        row, = port_goals.batch([dict(jar=jar)], with_sounds=True)["releases"]
        report = row["diets"]
        rest = report["unbound"]
        self.assertEqual(rest["demo/Direct"]["food"]["items"], ["minecraft:bone"])
        self.assertTrue(rest["demo/Gated"]["food"]["tamed_only"])
        self.assertEqual(rest["demo/Gated"]["food"]["tags"], ["demo:fruit"])
        for name in ("Bypass", "Redirected"):
            self.assertIn("review", rest["demo/" + name]["food"])
        chosen = port_diets.select(report, {"demo:songbird": {"class": "demo/Finch", "use": ["food"]}})
        rust = port_diets.module(chosen).decode()
        self.assertIn('tamed && matches!(item, "minecraft:bone" | "minecraft:cod")', rust)
        example = dict(carrier="minecraft:wolf", feed="minecraft:cod", reject="minecraft:paper")
        cases = port_diet_checks.select({"demo:songbird": example}, chosen, port_jar.Release(jar))
        commands = port_diet_checks.scenario("demo", cases).decode()
        self.assertIn("bot expect entity-within", commands)
        self.assertIn("{Owner:[I;1,2,3,4]}", commands)
        self.assertEqual(commands.count("bot interact wolf"), 3)
        self.assertNotIn("#None", commands)
        with self.assertRaisesRegex(ValueError, "check the food"):
            port_diet_checks.select({"demo:songbird": dict(example, reject="minecraft:bone")},
                                    chosen, port_jar.Release(jar))

    def test_reviewed_feeding_uses_required_examples_and_the_measured_carrier(self):
        self.compile_fixture(SOURCES)
        jar = self.jar("first")
        port = self.root / "demo"
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        rules = port / "diet-rules.json"
        rules.write_text('{"demo:songbird":{"class":"demo/Finch","use":["food"]}}')
        example = dict(carrier="minecraft:chicken", feed="minecraft:apple", reject="minecraft:wheat_seeds")
        (port / "diet-checks.json").write_text(json.dumps({"demo:songbird": example}))
        plan = port_checks.generated([dict(port=str(port), jar=jar)], ["demo:song*"], ["helper"], "diets")
        case, = plan["cases"]
        self.assertEqual(case["packages"], ["demo", "helper"])
        self.assertEqual(case["feeding"]["demo:songbird"], dict(example, tag="demo:fruit"))
        commands = port_diet_checks.scenario("demo", case["feeding"]).decode()
        self.assertIn('summon demo:songbird', commands)
        self.assertIn('type=demo:songbird', commands)
        self.assertIn('bot expect entity-within 6 minecraft:chicken', commands)
        self.assertIn("No items were found && clear keeper #demo:fruit 0", commands)
        self.assertIn("Found 1 matching item && clear keeper minecraft:apple 0", commands)
        client = self.root / "client.txt"
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([jar, "--diets", str(rules), "--port", str(port),
                                               "--client-scenario", str(client), "--select", "demo:songbird"]), 0)
        self.assertEqual(client.read_text().count("client assert_pick"), 2)
        self.assertFalse((port / "src/release_diets.rs").exists())

        selected = {"demo:songbird": {"food": {"tags": ["demo:fruit"]}}}
        for invalid in [dict(example, reject="minecraft:apple"), dict(example, feed="minecraft:beetroot"),
                        dict(example, carrier="minecraft:chicken\nstop"), dict(example, reject="minecraft:air")]:
            with self.assertRaises(ValueError):
                port_diet_checks.select({"demo:songbird": invalid}, selected, port_jar.Release(jar))
        with self.assertRaisesRegex(ValueError, "no selected release food"):
            port_diet_checks.select({"demo:songbird": example}, {}, port_jar.Release(jar))
        with self.assertRaisesRegex(ValueError, "check the food"):
            port_diet_checks.select({"demo:songbird": example}, selected,
                                    port_jar.Release(self.jar("new", "carrot")))

    def test_draft_examples_skip_conditional_and_optional_members_and_break_cycles(self):
        jar = self.root / "tags.jar"
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("data/demo/tags/items/bait.json", json.dumps({
                "values": [{"id": "minecraft:cod", "required": False}, "#demo:cycle", "#demo:maybe"]}))
            release.writestr("data/demo/tags/items/cycle.json", '{"values":["#demo:bait","apple"]}')
            release.writestr("data/demo/tags/items/maybe.json", '{"conditions":[],"values":["potato"]}')
        self.assertEqual(list(port_diet_checks.members(port_jar.Release(jar), "demo:bait")), ["minecraft:apple"])

    def test_food_examples_include_game_tags_but_never_bypass_a_replacement(self):
        tags = self.root / "minecraft/tags/item"
        tags.mkdir(parents=True)
        (tags / "flowers.json").write_text('{"values":["#minecraft:small_flowers"]}')
        (tags / "small_flowers.json").write_text('{"values":["dandelion"]}')
        with patch.object(port_diet_checks, "VANILLA", self.root):
            for replace in (False, True):
                jar = self.root / "flowers.jar"
                with zipfile.ZipFile(jar, "w") as release:
                    release.writestr("data/demo/tags/items/food.json", '{"values":["#minecraft:flowers"]}')
                    release.writestr("data/minecraft/tags/items/flowers.json",
                                     json.dumps(dict(replace=replace, values=["demo:blossom"])))
                choices = list(port_diet_checks.members(port_jar.Release(jar), "demo:food"))
                self.assertEqual(choices, [] if replace else ["demo:blossom", "minecraft:dandelion"])

    def test_second_feeds_require_consumption_before_the_equipment_change(self):
        release = port_jar.Release(self.jar("two"))
        chosen = {"demo:owl": {"food": {"tags": ["demo:fruit"]}}}
        row = dict(carrier="minecraft:parrot", feed="minecraft:apple", reject="minecraft:paper")
        for setup in [dict(feed_twice=True), dict(helmet="demo:hat")]:
            checks = port_diet_checks.select({"demo:owl": dict(row, **setup)}, chosen, release)
            for script, use in [(port_diet_checks.scenario("demo", checks), "bot interact"),
                                (port_diet_checks.client_scenario(checks), "client use")]:
                _, wrong, first, second = script.decode().split(use)
                self.assertIn("Found 2 matching", wrong)
                self.assertIn("InLove", first)
                self.assertIn("Found 1 matching", first)
                self.assertNotIn("data merge", first)
                self.assertEqual("armor.head with demo:hat" in first, "helmet" in setup)
                self.assertIn("Found 1 matching", second)
                self.assertIn("[1-6][0-9][0-9]$", second)
        for invalid in [dict(feed_twice=1), dict(helmet="demo:hat\nstop"), dict(helmet="demo:hat", feed_twice=True)]:
            with self.assertRaises(ValueError):
                port_diet_checks.select({"demo:owl": dict(row, **invalid)}, chosen, release)

    def test_binding_exact_registry_guards_and_safe_adoption(self):
        self.compile_fixture(SOURCES)
        jar = self.jar("first")
        row, = port_goals.batch([dict(jar=jar)], with_sounds=True)["releases"]
        diets = row["diets"]
        bird = diets["species"]["demo:songbird"]
        self.assertEqual(bird["food"]["tags"], ["demo:fruit"])
        self.assertEqual(bird["pickup"]["tags"], ["demo:nectar"])
        self.assertEqual(bird["pickup_heal"]["amount"], 3.5)
        self.assertEqual(bird["tempt"]["tags"], ["demo:nectar", "demo:fruit"])
        self.assertEqual(bird["tempt"]["ingredient"][1], "BAIT")
        self.assertIsNone(bird["tempt"]["resources"]["demo:nectar"])
        self.assertEqual(set(bird["food"]["resources"]), {"demo:fruit", "demo:local"})
        self.assertEqual(bird["food"]["bindings"][0]["helper"][1], "item")
        self.assertNotIn("sdk", row["classes"]["demo/Finch"][0])
        self.assertNotIn("demo:unsafe", diets["suggestions"])
        refused = diets["unbound"]
        self.assertIn("conditional", refused["demo/Guarded"]["food"]["review"])
        self.assertIn("conditional", refused["demo/Guarded"]["pickup"]["review"])
        self.assertIn("custom", refused["demo/Guarded"]["pickup_heal"]["review"])
        self.assertIn("static final", refused["demo/Guarded"]["tempt"]["review"])
        self.assertIn("item tag", refused["demo/Unsafe"]["food"]["review"])
        self.assertIn("multiple", refused["demo/Unsafe"]["tempt"]["review"])
        self.assertEqual(diets["species"]["demo:rare"]["class"], "demo/Finch")
        with self.assertRaisesRegex(ValueError, "block immunity"):
            port_entity_bindings.select(jar, None, row["entities"]["supported"], {
                "demo:rare": {"class": "demo/Finch", "carrier": "minecraft:chicken"}})

        port = self.root / "demo"
        row["port"] = str(port)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        rules = port / "diet-rules.json"
        rules.write_text(json.dumps({"demo:songbird": diets["suggestions"]["demo:songbird"]}))
        args = [jar, "--diets", str(rules), "--port", str(port)]
        previous = self.root / "old-rules.json"
        old = {"demo:songbird": {"class": "demo/Finch", "use": ["food", "tempt"]}}
        previous.write_text(json.dumps(old))
        output = port / "src/release_diets.rs"
        output.parent.mkdir()
        output.write_bytes(port_diets.module(port_diets.select(diets, old)))
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([*args, "--write", "--against", jar,
                                               "--against-diets", str(previous)]), 0)
        rust = output.read_text()
        self.assertIn('const SONGBIRD: &str = "demo:fruit"', rust)
        self.assertIn('const SONGBIRD: &str = "demo:nectar"', rust.split("mod pickup {")[1])
        self.assertIn('const SONGBIRD: f32 = 3.5;', rust)
        self.assertIn('priority: 3, speed: 1.25, can_scare: false, tags: &["demo:nectar", "demo:fruit"]', rust)
        self.assertNotIn("minecraft:apple", rust)
        generated, = port_plan.generated(row, row)
        self.assertEqual(generated["status"], "matches")
        port_modules.refresh([dict(port=str(port), jar=jar)], ["diet"], explicit=True, write=True)
        output.write_text(rust + "// edited")
        with self.assertRaisesRegex(ValueError, "locally edited"):
            port_modules.refresh([dict(port=str(port), jar=jar)], explicit=True, write=True)

    def test_nested_tag_and_helper_change_invalidate_unchanged_callbacks(self):
        self.compile_fixture(SOURCES)
        first, nested = self.jar("first"), self.jar("nested", "carrot")
        self.compile_fixture({**SOURCES, "demo/Tags": SOURCES["demo/Tags"].replace('"demo"', '"other"')})
        renamed = self.jar("renamed")
        rows = port_goals.batch([dict(jar=jar, against=first) for jar in (first, nested, renamed)],
                                with_sounds=True)["releases"]
        original, data, helper = [row["diets"] for row in rows]
        self.assertEqual(original["changed"], [])
        for report in (data, helper):
            self.assertEqual(report["changed"], ["demo:rare", "demo:songbird"])
            self.assertEqual(report["sources"]["demo/Finch"], original["sources"]["demo/Finch"])
        self.assertEqual(helper["species"]["demo:songbird"]["food"]["tags"], ["other:fruit"])
        policy = original["suggestions"]
        a, b = (port_diets.module(port_diets.select(report, policy)) for report in (original, data))
        self.assertEqual(a, b)
        policy["demo:rare"]["class"] = "demo/Unsafe"
        with self.assertRaisesRegex(ValueError, "factory"):
            port_diets.select(original, policy)
