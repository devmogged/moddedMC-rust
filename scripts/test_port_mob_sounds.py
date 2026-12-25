"""Check a sound event from a compiled Java getter through a generated native profile."""

import json
import zipfile
from types import SimpleNamespace

import port_goals
import port_mob_sounds as voices
import port_plan
from port_test_fixture import JavaFixture


SOURCES = {
    "net/minecraft/core/Registry": "public class Registry {}",
    "net/minecraft/core/registries/BuiltInRegistries": """
        import net.minecraft.core.Registry;
        public class BuiltInRegistries { public static Registry SOUND_EVENT; }""",
    voices.LOCATION: """
        public class ResourceLocation {
            public static ResourceLocation fromNamespaceAndPath(String ns, String key) { return null; }
        }""",
    voices.SOUND: """
        import net.minecraft.resources.ResourceLocation;
        public class SoundEvent { public static SoundEvent createVariableRangeEvent(ResourceLocation id) { return null; } }
        """,
    "net/minecraft/world/damagesource/DamageSource": "public class DamageSource {}",
    voices.NEO + "DeferredHolder": "public class DeferredHolder<T> { public T get() { return null; } }",
    voices.NEO + "DeferredRegister": """
        import net.minecraft.core.Registry;
        import java.util.function.Supplier;
        public class DeferredRegister<T> {
            public static <T> DeferredRegister<T> create(Registry r, String ns) { return null; }
            public DeferredHolder<T> register(String path, Supplier<T> getter) { return null; }
        }""",
    "demo/OwlEntity": """
        import net.minecraft.core.registries.BuiltInRegistries;
        import net.minecraft.sounds.SoundEvent;
        import net.minecraft.resources.ResourceLocation;
        import net.minecraft.world.damagesource.DamageSource;
        import net.neoforged.neoforge.registries.*;
        class Voices {
            static final DeferredRegister<SoundEvent> EVENTS =
                DeferredRegister.create(BuiltInRegistries.SOUND_EVENT, "demo");
            static final DeferredHolder<SoundEvent> CALL = add("bird.call");
            static final DeferredHolder<SoundEvent> MISSING = add("missing");
            static final DeferredHolder<SoundEvent> WRONG = bad("bird.call");

            static DeferredHolder<SoundEvent> add(String key) {
                return EVENTS.register(key, () -> SoundEvent.createVariableRangeEvent(
                    ResourceLocation.fromNamespaceAndPath("demo", key)));
            }
            static DeferredHolder<SoundEvent> bad(String key) {
                return EVENTS.register(key, () -> SoundEvent.createVariableRangeEvent(
                    ResourceLocation.fromNamespaceAndPath("wrong", key)));
            }
        }
        class OwlEntity {
            static { if (true) throw new AssertionError(); }
            boolean sleeping;
            SoundEvent getAmbientSound() { return sleeping ? null : Voices.CALL.get(); }
            SoundEvent getHurtSound(DamageSource source) { return Voices.CALL.get(); }
            SoundEvent getDeathSound() { return null; }
            float getSoundVolume() { return 2.5F; }
        }
        class BadEntity {
            SoundEvent getAmbientSound() { return Voices.MISSING.get(); }
            SoundEvent getDeathSound() { return Voices.WRONG.get(); }
        }""",
}


class MobSoundsTest(JavaFixture):
    def test_static_getters_files_and_regeneration(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for file in self.root.joinpath("demo").glob("*.class"):
                z.write(file, "demo/" + file.name)
            z.writestr("assets/demo/lang/en_us.json", '{"entity.demo.owl": "Owl"}')
            z.writestr("assets/demo/sounds.json", json.dumps({
                "bird.call": {"sounds": ["demo:bird"]}, "missing": {"sounds": [{"name": "demo:other"}]}}))
            z.writestr("assets/demo/sounds/bird.ogg", b"fixture")
        row, = port_goals.batch([{"jar": str(jar)}], with_sounds=True)["releases"]
        report = row["sounds"]
        self.assertFalse(report["classes"]["demo/BadEntity"]["supported"])
        self.assertEqual(set(report["classes"]["demo/OwlEntity"]["review"]), {"ambient"})
        rules = report["suggestions"]
        chosen = voices.select(report["classes"], rules)
        self.assertEqual(chosen, {"demo:owl": {"hurt": "demo:bird.call", "death": "", "volume": 2.5}})
        policy = self.root / "sound-rules.json"
        policy.write_text(json.dumps(rules))
        (self.root / "Cargo.toml").touch()
        args = SimpleNamespace(jar=jar, mob_sounds=policy, json=False, port=self.root, check=False,
                               write=True, against=None, scenario=self.root / "voice.txt", client_scenario=None, eat=False)
        catalog = self.root / "resources/assets/demo/moddedmc/local_sounds.json"
        catalog.parent.mkdir(parents=True)
        catalog.write_text('["custom"]')
        voices.run(args)
        self.assertEqual(json.loads(catalog.read_bytes()), ["custom", "bird.call"])
        self.assertIn(r"demo:bird\.call", args.scenario.read_text())
        self.assertIn("cmd summon demo:owl ", args.scenario.read_text())
        client = voices.scenario("demo", chosen, client=True).decode()
        self.assertIn("type=demo:owl", client)
        self.assertIn('assert_sound {"id":"demo:bird.call"', client)
        self.assertNotIn("since_tick", client)
        output = self.root / "src/release_sounds.rs"
        self.assertIn('None, Some("demo:bird.call"), Some(""), 2.5', output.read_text())
        entry = dict(port=str(self.root), jar=str(jar), sha256=row["sha256"])
        self.assertEqual(list(port_plan.generated(entry, row))[0]["status"], "matches")
        catalog.write_text('["custom"]')
        self.assertEqual(list(port_plan.generated(entry, row))[0]["status"], "differs")
        output.write_text("// local change")
        self.assertEqual(list(port_plan.generated(entry, row))[0]["status"], "differs")
        args.scenario, args.against = None, jar
        with self.assertRaisesRegex(ValueError, "edited"):
            voices.run(args)
        self.assertEqual(output.read_text(), "// local change")
        self.assertEqual(json.loads(catalog.read_bytes()), ["custom"])
        rules["demo:owl"]["catalog_only"] = True
        self.assertIsNone(voices.module(chosen, rules))

    def test_malformed_audio_does_not_hide_unrelated_registrations(self):
        visitor = voices.VoiceMethods(goals=True)
        visitor("assets", "assets/demo/sounds.json", b'{"bad":1, "bad":2}')
        self.assertIn("duplicate key", visitor.invalid["demo"])
        visitor("assets", "assets/other/lang/en_us.json", b'{"entity.other.owl": "Owl"}')
        self.assertEqual(visitor.names, {"other:owl"})

    def test_changed_overrides_require_review(self):
        rule = {"class": "demo/Owl", "events": ["hurt"]}
        rows = {"demo/Owl": {"supported": {"hurt": "demo:call"}, "review": {"volume": "dynamic"}}}
        with self.assertRaisesRegex(ValueError, "volume"):
            voices.select(rows, {"demo:owl": rule})
        rows["demo/Owl"]["review"] = {}
        with self.assertRaisesRegex(ValueError, "missing override"):
            voices.select(rows, {"demo:owl": dict(rule, events=["death"])})
        with self.assertRaisesRegex(ValueError, "invalid mob sound rule"):
            voices.select(rows, {"demo:owl": dict(rule, carrier="bad\nsummon")})


class WorldCueTest(JavaFixture):
    def setup_cues(self):
        import port_registry

        self.compile_fixture({
            voices.SOUND: "public class SoundEvent {}",
            "net/minecraft/sounds/SoundEvents": """public class SoundEvents {
                public static SoundEvent f_12473_, f_12534_, f_12535_, f_12486_,
                    EGG_THROW, LADDER_PLACE, COPPER_BREAK, GENERIC_EAT;
            }""",
            "net/minecraft/sounds/SoundSource": "public enum SoundSource { PLAYERS, BLOCKS }",
            "net/minecraft/core/BlockPos": "public class BlockPos {}",
            "net/minecraft/world/entity/player/Player": "public class Player {}",
            "net/minecraft/util/RandomSource": "public interface RandomSource { float nextFloat(); float m_188501_(); }",
            "net/minecraft/world/level/Level": """import net.minecraft.core.BlockPos;
                import net.minecraft.sounds.*;
                import net.minecraft.util.RandomSource;
                import net.minecraft.world.entity.player.Player;
                public class Level {
                    public RandomSource random, f_46441_;
                    public RandomSource getRandom() { return random; }
                    public RandomSource m_213780_() { return f_46441_; }
                    public void playSound(Player p, double x, double y, double z, SoundEvent e, SoundSource s, float v, float q) {}
                    public void playSound(Player p, BlockPos pos, SoundEvent e, SoundSource s, float v, float q) {}
                    public void m_6263_(Player p, double x, double y, double z, SoundEvent e, SoundSource s, float v, float q) {}
                    public void m_5594_(Player p, BlockPos pos, SoundEvent e, SoundSource s, float v, float q) {}
                }""",
            "net/minecraft/server/level/ServerLevel": "public class ServerLevel extends net.minecraft.world.level.Level {}",
            "trial/Legacy": """import net.minecraft.core.BlockPos;
                import net.minecraft.sounds.*;
                import net.minecraft.util.RandomSource;
                import net.minecraft.world.level.Level;
                import net.minecraft.server.level.ServerLevel;
                public class Legacy {
                    public void ink(Level l) {
                        l.m_6263_(null, 0, 0, 0, SoundEvents.f_12473_, SoundSource.PLAYERS, 0.5f,
                            (l.m_213780_().m_188501_() * 0.7f + 0.25f) * 0.5f);
                    }
                    public void crack(ServerLevel l, BlockPos p, RandomSource r) {
                        l.m_5594_(null, p, SoundEvents.f_12534_, SoundSource.BLOCKS, 0.7f, 0.9f + r.m_188501_() * 0.2f);
                    }
                    public void hatch(Level l, BlockPos p) {
                        l.m_5594_(null, p, SoundEvents.f_12535_, SoundSource.BLOCKS, 0.7f, 0.9f + l.f_46441_.m_188501_() * 0.2f);
                    }
                    public void lay(Level l, BlockPos p) {
                        l.m_5594_(null, p, SoundEvents.f_12486_, SoundSource.BLOCKS, 0.3f, 0.9f + l.f_46441_.m_188501_() * 0.2f);
                    }
                }""",
            "trial/Modern": """import net.minecraft.sounds.*;
                import net.minecraft.world.level.Level;
                public class Modern {
                    public void egg(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 0.5f,
                            0.4f / (l.getRandom().nextFloat() * 0.4f + 0.8f));
                    }
                    public void ladder(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.LADDER_PLACE, SoundSource.BLOCKS, 1f, 1f);
                    }
                }""",
            "trial/Fixed": """import net.minecraft.core.BlockPos;
                import net.minecraft.sounds.*;
                import net.minecraft.world.level.Level;
                public class Fixed {
                    public static void apply(Level l, BlockPos pos) {
                        l.playSound(null, pos, SoundEvents.COPPER_BREAK, SoundSource.PLAYERS, 1, 1.45f);
                    }
                }""",
            "trial/Bad": """import net.minecraft.sounds.*;
                import net.minecraft.world.level.Level;
                public class Bad {
                    public void twice(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 1, 1);
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 1, 1);
                    }
                    public void twoDraws(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 1,
                            l.getRandom().nextFloat() + l.getRandom().nextFloat());
                    }
                    public void zero(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 1,
                            0.4f / (l.getRandom().nextFloat() * 0.4f));
                    }
                    public void underflow(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 1,
                            0.0f / ((l.getRandom().nextFloat() + 1.0f) * 1e-30f * 1e-20f));
                    }
                    public void branch(Level l, boolean b) {
                        l.playSound(null, 0, 0, 0, SoundEvents.EGG_THROW, SoundSource.PLAYERS, 1, b ? 1 : 2);
                    }
                    public void unreviewed(Level l) {
                        l.playSound(null, 0, 0, 0, SoundEvents.GENERIC_EAT, SoundSource.PLAYERS, 1, 1);
                    }
                    SoundEvent sound() { return SoundEvents.EGG_THROW; }
                    public void computed(Level l) {
                        l.playSound(null, 0, 0, 0, sound(), SoundSource.PLAYERS, 1, 1);
                    }
                }""",
        })
        self.native_sounds = self.root / "registry"
        self.native_sounds.mkdir()
        # The test registry is a distinct fixture, not a fabricated release
        # mapping. Every actual generation must also check the native pin.
        (self.native_sounds / "sounds.json").write_text(json.dumps(sorted(
            {value.removeprefix("minecraft:") for value in voices._CUE_EVENTS.values()})))
        return port_registry

    def jar(self, namespace, owner, *, shadow=False):
        jar = self.root / (namespace + ".jar")
        member = owner + ".class"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", json.dumps({"id": namespace}))
            archive.write(self.root / member, member)
            if shadow:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.write(self.root / member, "META-INF/versions/25/" + member)
        return jar

    @staticmethod
    def policy(namespace, owner, names):
        return dict(namespace=namespace, cues={symbol: dict(owner=owner, methods=[method],
                                                            descriptor=desc, sample=sample)
                    for symbol, method, desc, sample in names})

    def test_three_actual_style_world_cue_modules_use_one_operand_reader_and_adopt(self):
        import hashlib
        from unittest.mock import patch

        import port_modules
        registry = self.setup_cues()
        level = "Lnet/minecraft/world/level/Level;"
        server = "Lnet/minecraft/server/level/ServerLevel;"
        pos = "Lnet/minecraft/core/BlockPos;"
        random = "Lnet/minecraft/util/RandomSource;"
        cases = (
            ("legacy", "trial/Legacy", [
                ("INK", "ink", f"({level})V", True),
                ("CRACK", "crack", f"({server}{pos}{random})V", True),
                ("HATCH", "hatch", f"({level}{pos})V", True),
                ("LAY", "lay", f"({level}{pos})V", True),
            ], {"INK": ("minecraft:entity.snowball.throw", "PLAYERS", 0.5, "(sample * 0.7 + 0.25) * 0.5"),
                 "CRACK": ("minecraft:entity.turtle.egg_crack", "BLOCKS", 0.7, "0.9 + sample * 0.2"),
                 "HATCH": ("minecraft:entity.turtle.egg_hatch", "BLOCKS", 0.7, "0.9 + sample * 0.2"),
                 "LAY": ("minecraft:entity.turtle.lay_egg", "BLOCKS", 0.3, "0.9 + sample * 0.2")}),
            ("modern", "trial/Modern", [
                ("EGG", "egg", f"({level})V", True),
                ("LADDER", "ladder", f"({level})V", False),
            ], {"EGG": ("minecraft:entity.egg.throw", "PLAYERS", 0.5, "0.4 / (sample * 0.4 + 0.8)"),
                 "LADDER": ("minecraft:block.ladder.place", "BLOCKS", 1.0, "1.0")}),
            ("fixed", "trial/Fixed", [
                ("APPLICATION", "apply", f"({level}{pos})V", False),
            ], {"APPLICATION": ("minecraft:block.copper.break", "PLAYERS", 1.0, "1.45")}),
        )
        with patch.object(registry, "ASSETS", self.native_sounds):
            for namespace, owner, names, expected in cases:
                with self.subTest(namespace=namespace):
                    jar = self.jar(namespace, owner)
                    digest = hashlib.sha256(jar.read_bytes()).hexdigest()
                    policy = self.policy(namespace, owner, names)
                    chosen = voices.released_world_cues(jar, policy, digest)
                    self.assertEqual({name: (cue["event"], cue["category"], cue["volume"],
                                             voices._cue_pitch_rust(cue["pitch"])) for name, cue in chosen.items()},
                                     expected)
                    port = self.root / namespace
                    port.mkdir()
                    (port / "Cargo.toml").write_text(f'[package]\nname = "{namespace}"\n')
                    (port / "world_cues-rules.json").write_text(json.dumps(policy))
                    initial = port_modules.initial_modules(port, jar, {"world_cues"}, expected=digest, write=True)
                    self.assertEqual(initial["changes"], [voices.WORLD_CUES])
                    self.assertFalse(initial["receipt_written"])
                    self.assertFalse((port / port_modules.LOCK).exists())
                    emitted = (port / voices.WORLD_CUES).read_bytes()
                    self.assertEqual(emitted, voices.world_cues_module(chosen))
                    port_modules.refresh([dict(port=str(port), jar=str(jar))], adopt={"world_cues"},
                                         explicit=True, write=True)
                    self.assertEqual(port_modules.read_lock(port)["modules"]["world_cues"]["sha256"],
                                     hashlib.sha256(emitted).hexdigest())

    def test_world_cue_reader_rejects_unproved_draw_operands_pin_and_shadow(self):
        import hashlib
        from unittest.mock import patch

        registry = self.setup_cues()
        level = "Lnet/minecraft/world/level/Level;"
        jar = self.jar("bad", "trial/Bad")
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        with patch.object(registry, "ASSETS", self.native_sounds):
            for name, desc, sample, message in (
                ("twice", f"({level})V", False, "ambiguous"),
                ("twoDraws", f"({level})V", True, "repeated"),
                ("zero", f"({level})V", True, "divide by zero"),
                ("underflow", f"({level})V", True, "divide by zero"),
                ("branch", f"({level}Z)V", False, "branched"),
                ("unreviewed", f"({level})V", False, "unreviewed"),
                ("computed", f"({level})V", False, "world cue event"),
            ):
                policy = self.policy("bad", "trial/Bad", [("CUE", name, desc, sample)])
                with self.subTest(method=name), self.assertRaisesRegex(ValueError, message):
                    voices.released_world_cues(jar, policy, digest)
            modern = self.jar("modern", "trial/Modern")
            live = hashlib.sha256(modern.read_bytes()).hexdigest()
            policy = self.policy("modern", "trial/Modern", [("CUE", "ladder", f"({level})V", False)])
            with self.assertRaisesRegex(ValueError, "archive or namespace"):
                voices.released_world_cues(modern, policy, "0" * 64)
            bad_sample = self.policy("modern", "trial/Modern", [("CUE", "ladder", f"({level})V", True)])
            with self.assertRaisesRegex(ValueError, "draw count"):
                voices.released_world_cues(modern, bad_sample, live)
            shadow = self.jar("shadow", "trial/Modern", shadow=True)
            shadow_policy = dict(policy, namespace="shadow")
            with self.assertRaisesRegex(ValueError, "version-specific"):
                voices.released_world_cues(shadow, shadow_policy, hashlib.sha256(shadow.read_bytes()).hexdigest())
            (self.native_sounds / "sounds.json").write_text("[]")
            with self.assertRaisesRegex(ValueError, "missing from the native sound registry"):
                voices.released_world_cues(modern, policy, live)
