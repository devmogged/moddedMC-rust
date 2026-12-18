"""A cross-loader creature, including the actual holder, forwarded attributes and spawn egg."""

import zipfile

import port_entities
import port_goals
from port_test_fixture import JavaFixture
from test_port_entities import ENTITY, NEO, SOURCES

ARCH = "dev/architectury/registry/registries/"
ITEM = "net/minecraft/world/item/"
REGISTRIES = "net/minecraft/core/registries/Registries"
HOLDER = NEO + "registries/DeferredHolder"


class CrossLoader(JavaFixture):
    def jar(self, *changes):
        demo = """
            import dev.architectury.registry.registries.*;
            import java.util.function.*;
            import net.minecraft.core.registries.Registries;
            import net.minecraft.world.entity.*;
            import net.minecraft.world.entity.ai.attributes.*;
            import net.minecraft.world.entity.animal.Animal;
            import net.minecraft.world.item.*;
            import net.minecraft.world.level.Level;
            import net.neoforged.neoforge.event.entity.EntityAttributeCreationEvent;

            class Finch extends Animal {
                Finch(EntityType type, Level level) {}
                static AttributeSupplier.Builder attributes() {
                    return Animal.createLivingAttributes().add(Attributes.MAX_HEALTH, 8);
                }
            }
            class Registry {
                static final DeferredRegister TYPES = DeferredRegister.create("demo", Registries.ENTITY_TYPE);
                static final DeferredRegister DECOY = DeferredRegister.create("demo", Registries.BLOCK_ENTITY_TYPE);
                static final RegistrySupplier<EntityType> FIRST = TYPES.register("bird",
                    () -> EntityType.Builder.of(Finch::new, MobCategory.CREATURE).sized(.5f, .6f).build("bird"));
                static final RegistrySupplier<EntityType> OTHER = DECOY.register("other", () -> null);
                static final DeferredSupplier<?> TAB = null;
                static final Supplier<SpawnEggItem> EGG = Platform.egg("speckled",
                    FIRST, 0xff123456, 0xabcdef, new Item.Properties().arch$tab(TAB));
            }
            class Server {
                static void register(EntityAttributeCreationEvent event) {
                    Common.attributes((type, builder) -> event.put(type, builder.build()));
                }
            }
            class Common {
                static void attributes(BiConsumer<EntityType, AttributeSupplier.Builder> submit) {
                    submit.accept(Registry.FIRST.get(), Finch.attributes());
                }
            }
            class Platform {
                static Supplier<SpawnEggItem> egg(String id, Supplier<EntityType> type, int a, int b, Item.Properties p) {
                    return Loader.egg(id, type, a, b, p);
                }
            }
            class Loader {
                static final net.neoforged.neoforge.registries.DeferredRegister ITEMS =
                    net.neoforged.neoforge.registries.DeferredRegister.create(Registries.ITEM, "demo");
                static <T> Supplier<T> add(String id, Supplier<T> factory) { return ITEMS.register(id, factory); }
                static Supplier<SpawnEggItem> egg(String id, Supplier<EntityType> type, int a, int b, Item.Properties p) {
                    return add(id, () -> new SpawnEggItem(type.get(), a, b, p));
                }
            }
        """
        for before, after in changes:
            self.assertIn(before, demo)
            demo = demo.replace(before, after)
        sources = SOURCES | {
            "demo/Release": demo,
            REGISTRIES: SOURCES[REGISTRIES].replace("ENTITY_TYPE,", "ITEM, ENTITY_TYPE,"),
            HOLDER: SOURCES[HOLDER].replace("DeferredHolder<T> {", "DeferredHolder<T> implements java.util.function.Supplier<T> {"),
            ENTITY + "animal/Animal": """public class Animal extends net.minecraft.world.entity.Mob {
                public static net.minecraft.world.entity.ai.attributes.AttributeSupplier.Builder createLivingAttributes() {
                    throw new AssertionError();
                }
            }""",
            ARCH + "DeferredSupplier": "public interface DeferredSupplier<T> extends java.util.function.Supplier<T> {}",
            ARCH + "RegistrySupplier": "public interface RegistrySupplier<T> extends DeferredSupplier<T> {}",
            ARCH + "DeferredRegister": """public class DeferredRegister {
                public static DeferredRegister create(String ns, net.minecraft.resources.ResourceKey kind) { return null; }
                public <T> RegistrySupplier<T> register(String id, java.util.function.Supplier<T> factory) { return null; }
            }""",
            ITEM + "Item": """public class Item { public static class Properties {
                public Properties arch$tab(dev.architectury.registry.registries.DeferredSupplier<?> tab) { return this; }
            }}""",
            ITEM + "SpawnEggItem": """public class SpawnEggItem extends Item {
                public SpawnEggItem(net.minecraft.world.entity.EntityType type, int a, int b, Properties p) {}
            }""",
        }
        self.compile_fixture(sources)
        jar = self.root / "release.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
        return jar

    def test_register_and_forward_exact_arguments_between_classes(self):
        jar = self.jar()
        _, result = port_entities.scan(jar)
        self.assertEqual(set(result["supported"]), {"demo:bird"})
        self.assertFalse(result["review"])
        row = result["supported"]["demo:bird"]
        self.assertEqual(row["class"], "demo/Finch")
        self.assertEqual(row["size"], [.5, .6])
        self.assertEqual(row["attributes"], {"minecraft:max_health": 8})
        self.assertEqual(result["eggs"], {
            "demo:speckled": dict(entity="demo:bird", colors=[0x123456, 0xabcdef], rarity="common")})
        combined, = port_goals.batch([dict(jar=str(jar))], with_sounds=True)["releases"]
        self.assertEqual(combined["entities"], result)

    def test_miswired_callback_and_swapped_colors_are_not_verified(self):
        jar = self.jar(("event.put(type, builder.build())", "event.put(Registry.OTHER.get(), builder.build())"),
                       ("Loader.egg(id, type, a, b, p)", "Loader.egg(id, type, b, a, p)"))
        _, result = port_entities.scan(jar)
        self.assertFalse(result["supported"])
        self.assertIn("demo:bird", result["review"])
        self.assertFalse(result["eggs"])

    def test_conditional_helper_or_mutable_registry_loses_authority(self):
        jar = self.jar(("submit.accept(", "if (Math.random() > 0.5) submit.accept("),
                       ("static final net.neoforged", "static net.neoforged"))
        _, result = port_entities.scan(jar)
        self.assertFalse(result["supported"])
        self.assertIn("demo:bird", result["review"])
        self.assertFalse(result["eggs"])

    def test_direct_egg_route_separate_registry_no_creative_tab(self):
        jar = self.jar(("Platform.egg(", "Loader.egg("), (".arch$tab(TAB)", ""),
                       ("class Loader {", "class Items {"),
                       ("return ITEMS.register(id, factory); }", "return ITEMS.register(id, factory); } } class Loader {"),
                       ("return add(id,", "return Items.add(id,"),
                       ('Registries.ITEM, "demo"', 'Registries.ITEM, "eggs"'))
        _, result = port_entities.scan(jar)
        self.assertEqual(set(result["eggs"]), {"eggs:speckled"})
        self.assertEqual(result["eggs"]["eggs:speckled"]["entity"], "demo:bird")

    def test_attribute_table_ambiguity_and_wrong_factory_slots(self):
        statement = "submit.accept(Registry.FIRST.get(), Finch.attributes());"
        jar = self.jar((statement, statement * 2),
                       ("new SpawnEggItem(type.get(), a, b, p)", "new SpawnEggItem(type.get(), b, a, p)"))
        _, result = port_entities.scan(jar)
        self.assertFalse(result["supported"])
        self.assertIn("no unique attribute event", result["review"]["demo:bird"])
        self.assertFalse(result["eggs"])

    def test_registry_kinds_cannot_be_substituted(self):
        jar = self.jar(("Registries.ITEM,", "Registries.BLOCK_ENTITY_TYPE,"))
        _, result = port_entities.scan(jar)
        self.assertIn("demo:bird", result["supported"])
        self.assertFalse(result["eggs"])

    def test_static_dispatch_resolves_the_nearest_declaring_class(self):
        jar = self.jar(("static AttributeSupplier.Builder attributes()", "static AttributeSupplier.Builder unrelated()"),
                       ("class Finch extends Animal {", """
            class Perching extends Animal {
                static AttributeSupplier.Builder attributes() {
                    return Animal.createLivingAttributes().add(Attributes.MAX_HEALTH, 16);
                }
            }
            class Birds extends Perching {
                static AttributeSupplier.Builder attributes() {
                    return Animal.createLivingAttributes().add(Attributes.MAX_HEALTH, 11);
                }
            }
            class Finch extends Birds {"""))
        _, result = port_entities.scan(jar)
        row = result["supported"]["demo:bird"]
        self.assertEqual(row["attributes"], {"minecraft:max_health": 11})
        self.assertEqual(row["attribute_builder"], "demo/Birds.attributes")
        self.assertEqual(row["attribute_reference"], "demo/Finch.attributes")
        self.assertEqual(row["class"], "demo/Finch")

    def test_custom_child_builder_cannot_fall_back_to_parent_default(self):
        jar = self.jar(("class Finch extends Animal {", """
            class Birds extends Animal {
                static AttributeSupplier.Builder attributes() {
                    return Animal.createLivingAttributes().add(Attributes.MAX_HEALTH, 11);
                }
            }
            class Finch extends Birds {"""),
                       ("return Animal.createLivingAttributes().add(Attributes.MAX_HEALTH, 8);",
                        "if (Math.random() > 0.5) return null; return Birds.attributes();"))
        _, result = port_entities.scan(jar)
        self.assertFalse(result["supported"])
        self.assertIn("demo:bird", result["review"])
