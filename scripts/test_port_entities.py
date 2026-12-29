"""Exercise real class files, policy validation, regeneration and the shared behavior scan."""

import io
import json
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from types import SimpleNamespace
from unittest.mock import patch

import port_breeding
import port_checks
import port_entities as entities
import port_entity_bindings as bindings
import port_goals
import port_native
import port_plan
from port_classfile import IndexedReleaseHashes
from port_test_fixture import JavaFixture


class LogicalEntityTraitsTest(unittest.TestCase):
    def test_registry_default_never_enables_implicit_attribute_bindings(self):
        builder = entities.ATTR_BUILDER
        owner = entities.ATTR + "Attributes"
        descriptor = "Lnet/minecraft/core/Holder;"
        opening = ("INVOKESTATIC", entities.ENTITY + "LivingEntity", "createLivingAttributes", entities.CREATE)
        def field(name):
            return ("GETSTATIC", owner, name, descriptor)
        default = ("INVOKEVIRTUAL", builder, "add", f"({descriptor})L{builder};")
        literal = ("INVOKEVIRTUAL", builder, "add", f"({descriptor}D)L{builder};")
        speed, interaction = field("ATTACK_SPEED"), field("ENTITY_INTERACTION_RANGE")
        seq = [opening, interaction, ("DOUBLE", "0"), literal, speed, default, ("ARETURN",)]
        with self.assertRaises(entities.SourceAttributes) as raised:
            entities.attributes(seq)
        self.assertEqual(raised.exception.values, {"minecraft:entity_interaction_range": 0})
        self.assertEqual(raised.exception.registry_defaults, ["minecraft:attack_speed"])
        for tail in ([speed, default], [speed, ("DOUBLE", "4"), literal],
                     [field("UNKNOWN"), default], [speed, ("INVOKEVIRTUAL", builder, "guess", default[3])]):
            with self.subTest(tail=tail):
                with self.assertRaises(ValueError) as invalid:
                    entities.attributes(seq[:-1] + tail + [("ARETURN",)])
                self.assertNotIsInstance(invalid.exception, entities.SourceAttributes)
        self.assertEqual(entities.attributes([opening, speed, ("DOUBLE", "4"), literal, ("ARETURN",)]),
                         {"minecraft:attack_speed": 4})

    def test_selected_entity_attribute_builder_refuses_numeric_version_shadows(self):
        common = dict(size=[0.5, 1.0], eyes=0.85, options=[])
        found = {
            "demo:direct": {**common, "class": "demo/Direct", "holder": "demo/Registry.DIRECT",
                            "attributes": {"minecraft:max_health": 12},
                            "attribute_builder": "demo/Direct.createAttributes"},
            "demo:inherited": {**common, "class": "demo/Child", "holder": "demo/Registry.CHILD",
                               "attributes": {"minecraft:max_health": 24}, "ancestors": ["demo/Parent"],
                               "attribute_reference": "demo/Child.createAttributes",
                               "attribute_builder": "demo/Parent.createAttributes"},
        }
        rules = {key: {"class": row["class"], "carrier": "minecraft:parrot"} for key, row in found.items()}
        original = json.dumps(found, sort_keys=True)
        hashes = {("class", f"demo/{owner}.class"): "base" for owner in ("Direct", "Child", "Parent")}

        def select(extra=(), policy=rules):
            release = SimpleNamespace(hashes=IndexedReleaseHashes(hashes | dict(extra)))
            return bindings.select(None, release, found, policy)

        def shadow(path, kind="class"):
            return [((kind, path), "different")]

        with patch.object(bindings, "labels", return_value={}):
            normal = select()
            generated = bindings.module(normal)
            self.assertIn(b'("minecraft:max_health", 12.0)', generated)
            self.assertIn(b'("minecraft:max_health", 24.0)', generated)
            for path, kind in (
                ("META-INF/versions/11/demo/Other.class", "class"),
                ("META-INF/versions/11/demo/Direct$Nested.class", "class"),
                ("META-INF/versions/11x/demo/Direct.class", "class"),
                ("META-INF/versions/11/demo/Direct.class.bak", "class"),
                ("META-INF/versions/11/demo/Parent.class", "other"),
            ):
                with self.subTest(path=path, kind=kind):
                    chosen = select(shadow(path, kind))
                    self.assertEqual(chosen, normal)
                    self.assertEqual(bindings.module(chosen), generated)

            for key, owner, survivor in (
                ("demo:direct", "demo/Direct", "demo:inherited"),
                ("demo:inherited", "demo/Parent", "demo:direct"),
            ):
                for version in ("9", "21", "01", "0"):
                    with self.subTest(key=key, version=version):
                        versioned = shadow(f"META-INF/versions/{version}/{owner}.class")
                        with self.assertRaisesRegex(ValueError, f"{key}: review versioned attribute builder {owner}"):
                            select(versioned)
                        chosen = select(versioned, {survivor: rules[survivor]})
                        self.assertEqual(chosen, {survivor: normal[survivor]})
                        self.assertEqual(bindings.module(chosen), bindings.module({survivor: normal[survivor]}))
        self.assertEqual(json.dumps(found, sort_keys=True), original)

    def test_an_interface_on_a_tamable_body_is_not_a_spawn_category(self):
        marker = "net/minecraft/world/entity/monster/Enemy"
        animal = "net/minecraft/world/entity/TamableAnimal"
        monster = "net/minecraft/world/entity/monster/Monster"
        rows = {
            ("demo/Hound", "<type>", animal): [("IMPLEMENTS", "demo/LocalEnemy")],
            ("demo/LocalEnemy", "<type>", "java/lang/Object"): [("IMPLEMENTS", marker)],
            ("demo/Magnetron", "<type>", monster): [],
            ("demo/Dinosaur", "<type>", animal): [],
            ("demo/Unknown", "<type>", "other/ExternalMob"): [],
        }

        class Archive:
            tables = {"--tables": rows}

            def add(self, owners):
                pass

        roots = {monster: True, animal: False, "java/lang/Object": False}
        query = lambda owner: entities.released_trait(Archive(), owner, marker, roots)
        self.assertIs(query("demo/Hound"), True)
        self.assertIs(query("demo/Magnetron"), True)
        self.assertIs(query("demo/Dinosaur"), False)
        self.assertIsNone(query("demo/Unknown"))

    def test_decodes_only_direct_or_transparently_forwarded_factories(self):
        kind, builder, factory, category, world, create, build, _ = entities.INTERMEDIARY_FACTORY
        target = "demo/Hull"
        ctor = f"(L{kind};L{world};)V"
        coded = ("LAMBDA", "create", f"()L{factory};", "STATIC", target, "allocate", ctor[:-1] + f"L{target};")
        makers = {coded[4:]: [("STATIC",), ("NEW", target), ("DUP",), ("LOAD", "0"), ("LOAD", "1"),
                             ("INVOKESPECIAL", target, "<init>", ctor), ("ARETURN",)],
                  (target, "<init>", ctor): [("INSTANCE",)]}

        class Archive:
            tables = {"--tables": makers}

            def add(self, owners):
                pass

        code = [coded, ("GETSTATIC", category, "boat", f"L{category};"),
                ("INVOKESTATIC", builder, create, f"(L{factory};L{category};)L{builder};"),
                ("FLOAT", "1.0"), ("FLOAT", "2.0"),
                ("INVOKEVIRTUAL", builder, "method_17687", f"(FF)L{builder};"),
                ("STRING", "hull"), ("INVOKEVIRTUAL", builder, build, f"({entities.STRING})L{kind};")]

        def match(ops):
            return entities.literal_entity_factory(ops, entities.INTERMEDIARY_FACTORY, Archive())

        self.assertEqual(match(code), ("hull", target))
        self.assertEqual(match([(*coded[:3], "CONSTRUCTOR", target, "<init>", ctor), *code[1:]]),
                         ("hull", target))
        makers[coded[4:]][4] = ("LOAD", "0")
        self.assertIsNone(match(code))

    def test_keeps_observed_negative_distinct_from_unknown_in_generated_code(self):
        out = entities.traits_module({"enemy": {"demo:animal": False, "demo:missing": None,
                                               "demo:hound": True}}).decode()
        self.assertIn('("enemy", "animal", false)', out)
        self.assertIn('("enemy", "hound", true)', out)
        self.assertNotIn("missing", out)
        self.assertLess(out.index('"animal"'), out.index('"hound"'))


ENTITY = entities.ENTITY
ATTR = entities.ATTR
NEO = "net/neoforged/neoforge/"
SOURCES = {
    "net/minecraft/resources/ResourceKey": "public class ResourceKey {}",
    "net/minecraft/core/registries/Registries": """public class Registries {
        public static net.minecraft.resources.ResourceKey ENTITY_TYPE, BLOCK_ENTITY_TYPE;
    }""",
    "net/minecraft/world/level/Level": "public class Level {}",
    ENTITY + "MobCategory": "public enum MobCategory { CREATURE }",
    ENTITY + "EntityType": """import net.minecraft.world.level.Level;
        public class EntityType {
            public interface EntityFactory { Mob create(EntityType type, Level level); }
            public static class Builder {
                public static Builder of(EntityFactory f, MobCategory c) { return new Builder(); }
                public Builder sized(float w, float h) { return this; }
                public Builder eyeHeight(float v) { return this; }
                public Builder fireImmune() { return this; }
                public EntityType build(String name) { return new EntityType(); }
            }
        }""",
    ENTITY + "Mob": """import net.minecraft.world.entity.ai.attributes.AttributeSupplier;
        public class Mob {
            public static AttributeSupplier.Builder createMobAttributes() { return null; }
        }""",
    "net/minecraft/core/Holder": "public class Holder {}",
    ATTR + "Attributes": """public class Attributes {
        public static net.minecraft.core.Holder MAX_HEALTH;
    }""",
    ATTR + "AttributeSupplier": """public class AttributeSupplier {
        public static class Builder {
            public Builder add(net.minecraft.core.Holder key, double value) { return this; }
            public AttributeSupplier build() { return new AttributeSupplier(); }
        }
    }""",
    NEO + "registries/DeferredHolder": """public class DeferredHolder<T> {
        public T get() { return null; }
    }""",
    NEO + "registries/DeferredRegister": """public class DeferredRegister {
        public static DeferredRegister create(net.minecraft.resources.ResourceKey key, String namespace) {
            return new DeferredRegister();
        }
        public <T> DeferredHolder<T> register(String name, java.util.function.Supplier<T> supplier) {
            return null;
        }
    }""",
    NEO + "event/entity/EntityAttributeCreationEvent": """public class EntityAttributeCreationEvent {
        public void put(net.minecraft.world.entity.EntityType type,
                        net.minecraft.world.entity.ai.attributes.AttributeSupplier attributes) {}
    }""",
    "demo/Release": """import net.minecraft.world.entity.*;
        import net.minecraft.world.level.Level;
        import net.minecraft.world.entity.ai.attributes.*;
        import net.minecraft.core.registries.Registries;
        import net.neoforged.neoforge.registries.*;
        import net.neoforged.neoforge.event.entity.EntityAttributeCreationEvent;
        class Finch extends Mob {
            Finch(EntityType type, Level level) {}
            public static AttributeSupplier.Builder stats() {
                return Mob.createMobAttributes().add(Attributes.MAX_HEALTH, 12.0);
            }
        }
        public class Release {
            static boolean enabled;
            static final DeferredRegister REG = DeferredRegister.create(Registries.ENTITY_TYPE, "demo");
            static final DeferredRegister OTHER = DeferredRegister.create(Registries.BLOCK_ENTITY_TYPE, "demo");
            static final DeferredHolder<EntityType> FIRST = REG.register("songbird", () ->
                EntityType.Builder.of(Finch::new, MobCategory.CREATURE).sized(0.3f, 1f)
                    .eyeHeight(0.75f).fireImmune().build("bird"));
            static final DeferredHolder<EntityType> SECOND = REG.register("rare", () ->
                EntityType.Builder.of(Finch::new, MobCategory.CREATURE).sized(0.35f, 1f).build("rare"));
            static final DeferredHolder<EntityType> DYNAMIC = REG.register("fragile", () ->
                EntityType.Builder.of(Finch::new, MobCategory.CREATURE).sized(0.35f, 1f).build("fragile"));
            static final DeferredHolder<EntityType> CONDITIONAL = REG.register("conditional", () ->
                enabled ? EntityType.Builder.of(Finch::new, MobCategory.CREATURE).sized(1f, 1f).build("maybe") : null);
            static final DeferredHolder<EntityType> UNBOUND = REG.register("missing", () -> null);
            static final DeferredHolder<EntityType> DECOY = OTHER.register("decoy", () -> null);
            static DeferredHolder<EntityType> MUTABLE = REG.register("mutable", () -> null);
            static AttributeSupplier.Builder fragile() {
                return Mob.createMobAttributes().add(Attributes.MAX_HEALTH, Math.random());
            }
            static void event(EntityAttributeCreationEvent event) {
                event.put(FIRST.get(), Finch.stats().build());
                event.put(SECOND.get(), Finch.stats().build());
                event.put(DYNAMIC.get(), fragile().build());
                event.put(CONDITIONAL.get(), Finch.stats().build());
            }
        }""",
}


class EntityTest(JavaFixture):
    def jar(self, name="demo", source=None):
        self.compile_fixture(source or SOURCES)
        jar = self.root / (name + ".jar")
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, "demo/" + path.name)
            archive.writestr("assets/demo/lang/en_us.json", '{"item.demo.bird_egg":"Finch Egg"}')
            archive.writestr("assets/demo/models/item/bird_egg.json", '{"parent":"minecraft:item/template_spawn_egg"}')
        return jar

    def test_warm_behavior_visitors_replay_only_consumed_class_and_definition_members(self):
        import port_mob_sounds
        from port_jar import Release, reuse_release_metadata

        jar = self.jar("visitor")
        language = "assets/demo/lang/en_us.json"
        sounds = "assets/demo/sounds.json"
        with zipfile.ZipFile(jar, "a") as archive:
            archive.writestr(sounds, '{"bird":{"sounds":["demo:bird"]}}')
            archive.writestr("assets/demo/textures/unused.png", b"unconsumed image fixture")
            archive.writestr("assets/demo/models/item/unused.json", "{}")
            archive.writestr("assets/demo/sounds/unused.ogg", b"opaque member fixture, not audio")
            # Classification is intentional: these mixin-named JSON paths
            # aren't assets to the cold behavior visitor either.
            archive.writestr("assets/mixinmod/lang/en_us.json", '{"entity.mixinmod.ignored":"Ignored"}')
            archive.writestr("assets/mixinmod/sounds.json", '{"ignored":{"sounds":["mixinmod:ignored"]}}')
            archive.write(self.root / "demo/Finch.class", "META-INF/versions/25/demo/Finch.class")
        with zipfile.ZipFile(jar) as archive:
            class_paths = [name for name in archive.namelist()
                           if name.endswith(".class") and not name.startswith("META-INF/")]

        for factory, assets in (
            (port_goals.GoalMethods, {language}),
            (lambda: port_mob_sounds.VoiceMethods(goals=True), {language, sounds}),
            (lambda: port_mob_sounds.VoiceMethods(goals=False), {language, sounds}),
        ):
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, entry, *args, **kwargs):
                reads.append(entry.filename if isinstance(entry, zipfile.ZipInfo) else entry)
                return original(archive, entry, *args, **kwargs)

            with self.subTest(factory=factory), reuse_release_metadata():
                cold, warm = factory(), factory()
                first = Release(jar, cold, normalize=False)
                with patch.object(zipfile.ZipFile, "read", counted):
                    second = Release(jar, warm, normalize=False)
                self.assertEqual(vars(warm), vars(cold))
                self.assertEqual((second.sha256, second.hashes, second.data, second.issues, second.converted),
                                 (first.sha256, first.hashes, first.data, first.issues, first.converted))
                # Real complete archive evidence remains available even when
                # the selected visitor doesn't need to inflate these bytes.
                self.assertIn(("assets", "assets/demo/sounds/unused.ogg"), second.hashes)
                self.assertCountEqual(reads, [*class_paths, *assets])

    def test_reviewed_behavior_modules_stream_only_their_actual_derived_evidence(self):
        import port_diets
        import port_mob_sounds
        import port_motion
        import port_placements
        from test_port_goals import AI, SOURCES as goals

        source = dict(SOURCES)
        source[ENTITY + "Mob"] = source[ENTITY + "Mob"].replace(
            "class Mob {", "class Mob { public net.minecraft.world.entity.ai.goal.GoalSelector goalSelector;")
        for name in ("GoalSelector", "Goal", "FloatGoal"):
            source[AI + name] = goals[AI + name]
        source[port_mob_sounds.SOUND] = "public class SoundEvent {}"
        source["demo/Release"] = source["demo/Release"].replace("class Finch extends Mob {", """
            class Finch extends Mob {
                protected void registerGoals() {
                    goalSelector.addGoal(3, new net.minecraft.world.entity.ai.goal.FloatGoal(this));
                }
                net.minecraft.sounds.SoundEvent getDeathSound() { return null; }""")
        jar = str(self.jar("selected", source))
        full, = port_goals.batch([dict(jar=jar)], with_sounds=True)["releases"]
        self.assertTrue(full["classes"]["demo/Finch"])
        self.assertEqual(full["sounds"]["classes"]["demo/Finch"]["supported"]["death"], "")
        self.assertIn("demo:songbird", full["entities"]["supported"])

        plans = [(dict(port=str(self.root / name), jar=jar), {family}) for name, family in (
            ("ships", "entity_traits"), ("goals", "goal"), ("voices", "sound"))]
        with (
            patch.object(port_goals, "goal_classes", wraps=port_goals.goal_classes) as goals_scan,
            patch.object(entities, "catalog", wraps=entities.catalog) as catalog,
            patch.object(port_breeding, "analyze", wraps=port_breeding.analyze) as breeding,
            patch.object(port_mob_sounds, "analyze", wraps=port_mob_sounds.analyze) as sound,
            patch.object(port_diets, "analyze", side_effect=AssertionError("unowned diet scan")),
            patch.object(port_motion, "analyze", side_effect=AssertionError("unowned movement scan")),
            patch.object(port_placements, "analyze", side_effect=AssertionError("unowned spawn scan")),
            patch.object(port_goals, "suggestions", side_effect=AssertionError("unowned survey suggestions")),
            patch.object(port_mob_sounds, "suggestions", side_effect=AssertionError("unowned sound suggestions")),
        ):
            result = port_goals.module_rows(plans)
            ships = next(result)
            self.assertEqual(ships, dict(plans[0][0], sha256=full["sha256"], entities=full["entities"]))
            self.assertEqual((goals_scan.call_count, catalog.call_count, breeding.call_count, sound.call_count),
                             (0, 1, 0, 0))
            ai = next(result)
            self.assertEqual(ai, dict(plans[1][0], sha256=full["sha256"], classes=full["classes"],
                                      controllers=full["controllers"], entities=full["entities"],
                                      breeding=full["breeding"]))
            self.assertEqual((goals_scan.call_count, catalog.call_count, breeding.call_count, sound.call_count),
                             (1, 2, 1, 0))
            voices = next(result)
            self.assertEqual(voices, dict(plans[2][0], sha256=full["sha256"],
                                          sounds={"classes": full["sounds"]["classes"]}))
            self.assertEqual((goals_scan.call_count, catalog.call_count, breeding.call_count, sound.call_count),
                             (1, 2, 1, 1))
            self.assertIsNone(next(result, None))

        # All remaining receipt families share the same dependency closure.
        # Compare the complete generated evidence rather than inventing a
        # selected class list or mocking any parsed methods.
        selected, = port_goals.module_rows([(dict(jar=jar), {"colors", "egg", "entity", "diet", "motion", "spawn"})])
        for field in ("sha256", "classes", "controllers", "entities", "diets", "motion", "spawns"):
            self.assertEqual(selected[field], full[field])
        self.assertEqual(set(selected), {"jar", "sha256", "classes", "controllers", "entities", "diets", "motion", "spawns"})

    def test_breeding_follows_the_registered_factory_and_rejects_a_null_update(self):
        from test_port_goals import AI, SOURCES as goals

        code = dict(SOURCES)
        code[ENTITY + "Entity"] = "public class Entity {}"
        code[ENTITY + "Mob"] = code[ENTITY + "Mob"].replace(
            "class Mob {", "class Mob extends Entity { public net.minecraft.world.entity.ai.goal.GoalSelector goalSelector;")
        code[ENTITY + "AgeableMob"] = "public class AgeableMob extends Mob {}"
        code[ENTITY + "animal/Animal"] = "public class Animal extends net.minecraft.world.entity.AgeableMob {}"
        code["net/minecraft/server/level/ServerLevel"] = "public class ServerLevel extends net.minecraft.world.level.Level {}"
        code[ENTITY + "EntityType"] = code[ENTITY + "EntityType"].replace(
            "class EntityType {", "class EntityType { public Entity create(Level level) { return null; }")
        for name in ("GoalSelector", "Goal"):
            code[AI + name] = goals[AI + name]
        code[AI + "BreedGoal"] = """public class BreedGoal extends Goal {
            public BreedGoal(net.minecraft.world.entity.animal.Animal a, double speed) {}
        }"""
        create = "(AgeableMob) Release.FIRST.get().create(level)"
        code["demo/Release"] = code["demo/Release"].replace("class Finch extends Mob {", """
            class Finch extends net.minecraft.world.entity.animal.Animal {
                protected void registerGoals() {
                    goalSelector.addGoal(7, new net.minecraft.world.entity.ai.goal.BreedGoal(this, 0.8));
                    goalSelector.addGoal(9, new net.minecraft.world.entity.ai.goal.BreedGoal(this, 0.8));
                }
                public AgeableMob getBreedOffspring(net.minecraft.server.level.ServerLevel level, AgeableMob mate) {
                    return (AgeableMob) Release.FIRST.get().create(level);
                }""")
        jar = str(self.jar("birth", code))
        code["demo/Release"] = code["demo/Release"].replace(create, "null")
        update = str(self.jar("no-child", code))
        old, new = port_goals.batch([dict(jar=jar), dict(jar=update, against=jar)], with_sounds=True)["releases"]
        kind = "demo:songbird"
        source = old["breeding"]["species"]
        self.assertEqual(source[kind]["factory"], "same")
        self.assertEqual(source["demo:rare"]["factory"], "other")
        self.assertIn(kind, new["breeding"]["changed"])
        rule = old["suggestions"][kind]
        reviewed = port_breeding.draft(rule, "minecraft:parrot", source[kind])
        self.assertTrue(reviewed["carrier_breeding"])
        self.assertIsNone(port_breeding.draft(rule, "minecraft:parrot", source["demo:rare"]))
        with self.assertRaisesRegex(ValueError, "requires carrier_breeding"):
            port_breeding.select(old["breeding"], {kind: dict(rule, carrier="minecraft:parrot")})
        policy = {kind: reviewed}
        with self.assertRaisesRegex(ValueError, "does not return this species"):
            port_breeding.select(new["breeding"], policy)
        chosen = port_goals.select(old["classes"], policy)
        self.assertEqual([port_goals.call(r) for r in chosen[kind]],
                         ["mobs.add_carrier_breeding_goal(registry, kind, 7, 0.8)?;"])
        port = self.root / "demo"
        (port / "Cargo.toml").write_text('[package]\nname = "demo"\n')
        (port / "goal-rules.json").write_text(json.dumps(policy))
        # Module-only refresh must still validate the released breeding factory,
        # not merely emit the unchanged BreedGoal instructions.
        requested = [(dict(port=str(port), jar=path), {"goal"}) for path in (jar, update)]
        for selected, baseline in zip(port_goals.module_rows(requested), (old, new), strict=True):
            entry = dict(port=str(port), jar=selected["jar"], sha256=selected["sha256"])
            expected, actual = {}, {}
            full_row, = port_plan.generated(entry, baseline, products=expected, families={"goal"})
            selected_row, = port_plan.generated(entry, selected, products=actual, families={"goal"})
            self.assertEqual((selected_row, actual), (full_row, expected))
            if selected["jar"] == jar:
                self.assertIn("goal", actual)
            else:
                self.assertEqual(selected_row["status"], "review")
                self.assertIn("does not return this species", selected_row["reason"])
                self.assertFalse(actual)
        report = port_checks.generated([dict(port=str(port), jar=jar)], ["demo:song*"], [], "breeding")
        case, = report["cases"]
        scenario = port_breeding.scenario("demo", case["births"]).decode()
        self.assertEqual(scenario.count("cmd summon demo:songbird "), 2)
        self.assertIn("cmd save-all flush", scenario)
        self.assertIn('type=demo:songbird', scenario.split("stop\nstart\n")[1])
        old["classes"]["demo/Finch"][1]["sdk"]["speed"] = 1.2
        with self.assertRaisesRegex(ValueError, "conflicting breeding"):
            port_goals.select(old["classes"], policy)

    def test_factories_join_event_holders_and_decline_dynamic_declarations(self):
        jar = self.jar()
        release, found, review = entities.extract(jar)
        self.assertEqual(set(found), {"demo:songbird", "demo:rare"})
        self.assertEqual(set(review), {"demo:fragile", "demo:missing", "demo:conditional"})
        bird = found["demo:songbird"]
        self.assertEqual((bird["class"], bird["eyes"], bird["size"]), ("demo/Finch", 0.75, [0.3, 1.0]))
        self.assertNotIn("default_eyes", bird)
        self.assertEqual(found["demo:rare"]["default_eyes"], 0.85)
        inferred = bindings.select(jar, release, found, {
            "demo:rare": {"class": "demo/Finch", "carrier": "minecraft:parrot"}})
        self.assertEqual(inferred["demo:rare"]["dimensions"], [0.35, 1.0, 0.85])
        self.assertEqual(bird["attributes"], {"minecraft:max_health": 12})
        self.assertEqual(port_goals.species_classes({"demo/Finch"}, {"demo:finch"}, found),
                         {"demo:songbird": "demo/Finch", "demo:rare": "demo/Finch"})
        rule = {"class": "demo/Finch", "carrier": "minecraft:parrot", "egg": "demo:bird_egg"}
        for change in (dict(eyes=0.5), {"class": "demo/Other"}, dict(carrier="demo:bird"),
                       dict(extra_attributes={"minecraft:max_health": 5}), dict(egg="demo:unknown")):
            with self.assertRaises(ValueError):
                bindings.select(jar, release, found, {"demo:songbird": rule | change})
        with self.assertRaisesRegex(ValueError, "repeated egg"):
            bindings.select(jar, release, found, {"demo:songbird": rule, "demo:rare": rule | dict(eyes=0.5)})

    def test_source_only_operand_preserves_exact_factory_but_cannot_generate(self):
        source = dict(SOURCES)
        source[ATTR + "Attributes"] = source[ATTR + "Attributes"].replace(
            "MAX_HEALTH;", "MAX_HEALTH, WATER_MOVEMENT_EFFICIENCY;")
        source["demo/Release"] = source["demo/Release"].replace(
            "add(Attributes.MAX_HEALTH, Math.random())",
            "add(Attributes.MAX_HEALTH, 20).add(Attributes.WATER_MOVEMENT_EFFICIENCY, 2)")
        jar = self.jar(source=source)
        _, catalog = entities.scan(jar)
        self.assertNotIn("demo:fragile", catalog["supported"])
        self.assertIn("minecraft:water_movement_efficiency", catalog["review"]["demo:fragile"])
        row, = catalog["factory_review"].values()
        self.assertEqual(row["holder"], "demo/Release.DYNAMIC")
        self.assertEqual(row["class"], "demo/Finch")
        self.assertEqual(row["size"], [0.35, 1.0])
        self.assertEqual(row["source_attributes"], {
            "minecraft:max_health": 20, "minecraft:water_movement_efficiency": 2})
        self.assertEqual(row["blocked_attributes"], {"minecraft:water_movement_efficiency": 2})
        self.assertNotIn("attributes", row)
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_native.main([str(jar), "--entities", "--json"]), 0)
        report = json.loads(output.getvalue())
        self.assertEqual(report["factory_review"], json.loads(json.dumps(catalog["factory_review"])))
        self.assertEqual(report["selected"], {})

    def test_default_declarations_are_source_evidence_not_native_values(self):
        source = dict(SOURCES)
        source[ATTR + "Attributes"] = source[ATTR + "Attributes"].replace(
            "MAX_HEALTH;", "MAX_HEALTH, ATTACK_SPEED, ENTITY_INTERACTION_RANGE, UNKNOWN;")
        source[ATTR + "AttributeSupplier"] = source[ATTR + "AttributeSupplier"].replace(
            "public AttributeSupplier build()",
            "public Builder add(net.minecraft.core.Holder key) { return this; } "
            "public Builder custom(net.minecraft.core.Holder key) { return this; } public AttributeSupplier build()")
        for expression, valid, explicit in (
                ("add(Attributes.ENTITY_INTERACTION_RANGE, 0).add(Attributes.ATTACK_SPEED)", True,
                 {"minecraft:entity_interaction_range": 0}),
                ("add(Attributes.ATTACK_SPEED)", True, {}),
                ("add(Attributes.ATTACK_SPEED).add(Attributes.ATTACK_SPEED, 4)", False, {}),
                ("add(Attributes.ATTACK_SPEED, 4).add(Attributes.ATTACK_SPEED)", False, {}),
                ("add(Attributes.ATTACK_SPEED).add(Attributes.ATTACK_SPEED)", False, {}),
                ("add(Attributes.ATTACK_SPEED).add(Attributes.UNKNOWN)", False, {}),
                ("custom(Attributes.ATTACK_SPEED)", False, {})):
            source["demo/Release"] = SOURCES["demo/Release"].replace(
                "add(Attributes.MAX_HEALTH, Math.random())", expression)
            with self.subTest(expression=expression):
                _, catalog = entities.scan(self.jar(source=source))
                self.assertNotIn("demo:fragile", catalog["supported"])
                row = catalog.get("factory_review", {}).get("demo:fragile")
                if valid:
                    self.assertEqual(row["source_registry_defaults"], ["minecraft:attack_speed"])
                    self.assertEqual(row["source_attributes"], explicit)
                    self.assertNotIn("attributes", row)
                    self.assertIn("registry defaults need review", catalog["review"]["demo:fragile"])
                else:
                    self.assertIsNone(row)

    def test_no_factory_review_for_incomplete_or_ambiguous_attribute_proof(self):
        source = dict(SOURCES)
        source[ATTR + "Attributes"] = source[ATTR + "Attributes"].replace(
            "MAX_HEALTH;", "MAX_HEALTH, WATER_MOVEMENT_EFFICIENCY, UNKNOWN;")
        for suffix in (
            ".add(Attributes.MAX_HEALTH, Math.random())",
            ".add(Attributes.WATER_MOVEMENT_EFFICIENCY, 1)",
            ".add(Attributes.UNKNOWN, 1)",
        ):
            source["demo/Release"] = SOURCES["demo/Release"].replace(
                "add(Attributes.MAX_HEALTH, Math.random())",
                "add(Attributes.WATER_MOVEMENT_EFFICIENCY, 2)" + suffix)
            with self.subTest(suffix=suffix):
                _, catalog = entities.scan(self.jar(source=source))
                self.assertNotIn("factory_review", catalog)
                self.assertNotIn("demo:fragile", catalog["supported"])

    def test_inherited_pose_method_rules_out_default_dimensions(self):
        source = dict(SOURCES)
        source[ENTITY + "Pose"] = "public class Pose {}"
        source[ENTITY + "EntityDimensions"] = "public class EntityDimensions {}"
        source["demo/Release"] = source["demo/Release"].replace("class Finch extends Mob {", """
            class Bird extends Mob {
                Bird(EntityType type) {}
                public EntityDimensions getDimensions(Pose pose) { return null; }
            }
            class Finch extends Bird {""").replace("Finch(EntityType type, Level level) {}",
                                                  "Finch(EntityType type, Level level) { super(type); }")
        _, found, _ = entities.extract(self.jar(source=source))
        self.assertEqual(found["demo:rare"]["geometry_methods"], ["demo/Bird.getDimensions"])
        self.assertNotIn("default_eyes", found["demo:rare"])

    def test_wired_project_plan_updates_and_local_edits(self):
        old = self.jar()
        port, rules, test = self.root / "birds", self.root / "rules.json", self.root / "eggs.txt"
        rules.write_text(json.dumps({"demo:songbird": {"class": "demo/Finch", "carrier": "minecraft:parrot",
                                                        "egg": "demo:bird_egg"}}))
        options = ["--entities", str(rules), "--port", str(port), "--write"]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([str(old), *options, "--init", "--description", "Birds 1.0",
                                               "--scenario", str(test)]), 0)
        module = port / "src/release_entities.rs"
        self.assertIn("release_entities::register(registry)", (port / "src/lib.rs").read_text())
        self.assertIn("set_fire_immune", module.read_text())
        self.assertIn("Finch Egg", module.read_text())
        self.assertIn("with demo:bird_egg", test.read_text())
        self.assertIn('mob:"demo:songbird"', test.read_text())
        self.assertIn("minecraft:in_fire", test.read_text())
        self.assertNotIn("stop\nstart", test.read_text())
        restart = self.root / "persist.txt"
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            flags = [str(old), "--port", str(port), "--entity-restart", "--scenario", str(restart)]
            with self.assertRaises(SystemExit):
                port_native.main(flags)
            self.assertFalse(restart.exists())
            self.assertEqual(port_native.main([*flags, "--entities", str(rules)]), 0)
        first, second = restart.read_text().split("stop\nstart")
        self.assertIn("add port_spawned", first)
        self.assertNotIn("save-all", first)
        self.assertIn("tag=port_spawned", second)
        self.assertIn('mob:"demo:songbird"', second)
        self.assertIn('id:"minecraft:max_health",base:12.0d', second)
        self.assertNotIn("summon", second)
        self.assertNotIn("item replace", second)
        new = self.jar("new", SOURCES | {"demo/Release": SOURCES["demo/Release"].replace("12.0", "13.0")})
        row, = port_goals.batch([dict(jar=new, against=old, port=port)], with_sounds=True)["releases"]
        self.assertEqual(row["entities"]["changes"]["changed"], ["demo:rare", "demo:songbird"])
        self.assertEqual(list(port_plan.generated(row, row))[0]["status"], "differs")
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            self.assertEqual(port_native.main([str(new), *options, "--against", str(old)]), 0)
            self.assertEqual(list(port_plan.generated(row, row))[0]["status"], "matches")
            module.write_text("// edited")
            with self.assertRaises(SystemExit):
                port_native.main([str(old), *options, "--against", str(new)])
        self.assertEqual(module.read_text(), "// edited")

    def test_repeated_id_has_no_winner(self):
        source = SOURCES["demo/Release"].replace('REG.register("rare"', 'REG.register("songbird"')
        with self.assertRaisesRegex(ValueError, "repeated entity ID"):
            entities.extract(self.jar(source=SOURCES | {"demo/Release": source}))


if __name__ == "__main__":
    unittest.main()
