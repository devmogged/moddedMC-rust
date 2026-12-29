"""Check a sound event from a compiled Java getter through a generated native profile."""

import json
import zipfile
from types import SimpleNamespace
import unittest

import port_goals
import port_mob_sounds as voices
import port_plan
from port_classfile import IndexedReleaseHashes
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


class VoiceAliasMetadataTest(unittest.TestCase):
    def setUp(self):
        # Only frozen membership markers; no audio data is read or decoded.
        self.hashes = {
            ("assets", "assets/demo/sounds/bird.ogg"): "verified member",
            ("assets", "assets/demo/sounds/other.ogg"): "verified member",
            ("assets", "assets/supplied/sounds/voice.ogg"): "verified member",
            ("assets", "assets/demo/sounds/../bad.ogg"): "unsafe fixture member",
        }

    @staticmethod
    def alias(name):
        return {"type": "event", "name": name}

    def test_direct_and_complete_same_namespace_aliases(self):
        catalog = {
            "demo:root": {"sounds": [self.alias("demo:left"), self.alias("demo:right"), "demo:other"]},
            "demo:left": {"sounds": [self.alias("demo:leaf")]},
            "demo:right": {"sounds": [self.alias("demo:leaf")]},
            "demo:leaf": {"sounds": ["demo:bird", {"name": "supplied:voice"}]},
        }
        self.assertTrue(voices.available("demo:leaf", catalog, self.hashes))
        self.assertTrue(voices.available("demo:root", catalog, self.hashes))
        self.assertFalse(voices.available("demo:root", catalog, {
            key: value for key, value in self.hashes.items() if key[1] != "assets/demo/sounds/bird.ogg"
        }))

    def test_direct_versioned_voice_owner_withholds_metadata_without_audio_reads(self):
        # Actual normalized registration and getter operands; the existing
        # test fixture has only a synthetic membership marker, not audio bytes.
        owner, owl, frog = "demo/Voices", "demo/Owl", "demo/Frog"
        register, holder = voices.NEO + "DeferredRegister", voices.NEO + "DeferredHolder"
        field = (owner, "CALL", f"L{holder};")
        registry = (owner, "EVENTS", f"L{register};")
        helper = (owner, "register", f"({voices.STRING})L{holder};")
        factory = (owner, "event", f"({voices.STRING})L{voices.SOUND};")
        methods = {
            (owner, "<clinit>", "()V"): [
                ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "SOUND_EVENT",
                 "Lnet/minecraft/core/Registry;"), ("STRING", "demo"),
                ("INVOKESTATIC", register, "create", f"(Lnet/minecraft/core/Registry;{voices.STRING})L{register};"),
                ("PUTSTATIC", *registry), ("STRING", "owl_call"), ("INVOKESTATIC", *helper),
                ("PUTSTATIC", *field), ("RETURN",)],
            (owner, "<holder>", "CALL"): [],
            helper: [
                ("GETSTATIC", *registry), ("ALOAD_0",), ("ALOAD_0",), ("PATH_SUPPLIER", *factory),
                ("INVOKEVIRTUAL", register, "register",
                 f"({voices.STRING}Ljava/util/function/Supplier;)L{holder};"), ("ARETURN",)],
            factory: [
                ("STRING", "demo"), ("ALOAD_0",),
                ("INVOKESTATIC", voices.LOCATION, "fromNamespaceAndPath",
                 f"({voices.STRING}{voices.STRING})L{voices.LOCATION};"),
                ("INVOKESTATIC", voices.SOUND, "createVariableRangeEvent",
                 f"(L{voices.LOCATION};)L{voices.SOUND};"), ("ARETURN",)],
            (owl, "getAmbientSound", f"()L{voices.SOUND};"): [
                ("GETSTATIC", *field), ("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"),
                ("CHECKCAST", voices.SOUND), ("ARETURN",)],
            (owl, "getHurtSound", f"({voices.DAMAGE})L{voices.SOUND};"): [("ACONST_NULL",), ("ARETURN",)],
            (owl, "getDeathSound", f"()L{voices.SOUND};"): [("CONTROL_FLOW",)],
            (owl, "getSoundVolume", "()F"): [("FLOAT", "1.5"), ("FRETURN",)],
            (frog, "getAmbientSound", f"()L{voices.SOUND};"): [("ACONST_NULL",), ("ARETURN",)],
            (frog, "getSoundVolume", "()F"): [("FLOAT", "0.5"), ("FRETURN",)],
        }
        visitor = SimpleNamespace(paths={owl, frog}, invalid={}, events={"demo:owl_call": {"sounds": ["demo:bird"]}})
        hashes = self.hashes | {("class", f"{name}.class"): "base" for name in (owner, owl, frog)}
        rules = {"demo:owl": {"class": owl, "events": ["ambient", "hurt", "volume"]},
                 "demo:frog": {"class": frog, "events": ["ambient", "volume"]}}
        entities = {key: {"class": rule["class"]} for key, rule in rules.items()}

        def analyze(extra=()):
            release = SimpleNamespace(hashes=IndexedReleaseHashes(hashes | dict(extra)))
            return voices.analyze(visitor, release, methods)

        def selection(profiles, key, *, catalog=False):
            selected = {key: dict(rules[key], catalog_only=True)} if catalog else {key: rules[key]}
            chosen = voices.select(profiles, selected)
            return chosen, voices.module(chosen, selected)

        def member(path, kind="class"):
            return [((kind, path), "versioned")]

        baseline = analyze()
        self.assertEqual(baseline[owl]["supported"], {"ambient": "demo:owl_call", "hurt": "", "volume": 1.5})
        self.assertEqual(baseline[owl]["review"], {"death": "conditional or unresolved sound"})
        self.assertEqual(baseline[frog]["supported"], {"ambient": "", "volume": 0.5})
        normal = {key: selection(baseline, key) for key in rules}
        self.assertIn(b'Some("demo:owl_call")', normal["demo:owl"][1])
        self.assertIsNone(selection(baseline, "demo:owl", catalog=True)[1])
        self.assertEqual(set(voices.suggestions(baseline, set(rules), entities)), set(rules))

        for path, kind in (
            ("META-INF/versions/21/demo/Other.class", "class"),
            ("META-INF/versions/21/demo/Owl$Nested.class", "class"),
            ("META-INF/versions/21x/demo/Owl.class", "class"),
            ("META-INF/versions/21/demo/Owl.class.bak", "class"),
            ("META-INF/versions/21/demo/Owl.class", "other"),
        ):
            with self.subTest(path=path, kind=kind):
                profiles = analyze(member(path, kind))
                self.assertEqual(profiles, baseline)
                for key, expected in normal.items():
                    self.assertEqual(selection(profiles, key), expected)

        for version in ("9", "21", "01", "0"):
            with self.subTest(version=version):
                profiles = analyze(member(f"META-INF/versions/{version}/demo/Owl.class"))
                blocked = profiles[owl]
                self.assertEqual(blocked["versioned_owner"], owl)
                self.assertEqual(blocked["base_supported"], baseline[owl]["supported"])
                self.assertEqual(blocked["supported"], {})
                self.assertEqual(blocked["review"]["death"], baseline[owl]["review"]["death"])
                for role in baseline[owl]["supported"]:
                    self.assertIn("versioned shadow of direct voice owner", blocked["review"][role])
                self.assertEqual(profiles[frog], baseline[frog])
                self.assertEqual(set(voices.suggestions(profiles, set(rules), entities)), {"demo:frog"})
                for catalog in (False, True):
                    with self.assertRaisesRegex(ValueError, "demo:owl: review versioned voice owner demo/Owl"):
                        selection(profiles, "demo:owl", catalog=catalog)
                self.assertEqual(selection(profiles, "demo:frog"), normal["demo:frog"])

    def test_rejects_incomplete_cyclic_unknown_or_external_event_closures(self):
        cases = (
            {"demo:root": {"sounds": ["demo:bird", self.alias("demo:root")]}},
            {"demo:root": {"sounds": [self.alias("demo:leaf")]},
             "demo:leaf": {"sounds": ["demo:bird", self.alias("demo:root")]}},
            {"demo:root": {"sounds": [self.alias("demo:missing")]}},
            {"demo:root": {"sounds": [self.alias("demo:empty")]}, "demo:empty": {"sounds": []}},
            {"demo:root": {"sounds": [self.alias("demo:broken")]}, "demo:broken": "bad definition"},
            {"demo:root": {"sounds": [self.alias("supplied:voice")]},
             "supplied:voice": {"sounds": ["supplied:voice"]}},
            {"demo:root": {"sounds": [{"type": "unknown", "name": "demo:bird"}]}},
            {"demo:root": {"sounds": [self.alias("bird")]}},
            {"demo:root": {"sounds": ["minecraft:unprovided"]}},
            {"demo:root": {"sounds": ["demo:../bad"]}},
        )
        for catalog in cases:
            with self.subTest(catalog=catalog):
                self.assertFalse(voices.available("demo:root", catalog, self.hashes))
        self.assertFalse(voices.available("demo:../root", {
            "demo:../root": {"sounds": ["demo:bird"]}
        }, self.hashes))

    def test_bounded_event_and_reference_counts(self):
        root = {"sounds": [self.alias(f"demo:voice{i}") for i in range(voices.MAX_SOUND_ALIAS_EVENTS - 1)]}
        catalog = {"demo:root": root, **{
            entry["name"]: {"sounds": ["demo:bird"]} for entry in root["sounds"]
        }}
        self.assertTrue(voices.available("demo:root", catalog, self.hashes))
        root["sounds"].append(self.alias("demo:extra"))
        catalog["demo:extra"] = {"sounds": ["demo:bird"]}
        self.assertFalse(voices.available("demo:root", catalog, self.hashes))
        leaf = {"demo:root": {"sounds": ["demo:bird"] * voices.MAX_SOUND_ALIAS_REFS}}
        self.assertTrue(voices.available("demo:root", leaf, self.hashes))
        leaf["demo:root"]["sounds"].append("demo:bird")
        self.assertFalse(voices.available("demo:root", leaf, self.hashes))

    def test_depth_bound_including_shared_verified_subtrees(self):
        depth = voices.MAX_SOUND_ALIAS_HOPS
        # Shared descendants are checked once, not expanded exponentially.
        catalog = {f"demo:n{i}": {"sounds": [self.alias(f"demo:n{i + 1}")] * 2}
                   for i in range(depth)}
        catalog[f"demo:n{depth}"] = {"sounds": ["demo:bird"]}
        self.assertTrue(voices.available("demo:n0", catalog, self.hashes))
        catalog[f"demo:n{depth}"] = {"sounds": [self.alias("demo:extra")]}
        catalog["demo:extra"] = {"sounds": ["demo:bird"]}
        self.assertFalse(voices.available("demo:n0", catalog, self.hashes))

        # A subtree memoized on a short path must not permit a deeper path.
        shared = {"demo:root": {"sounds": [self.alias("demo:shared0"), self.alias("demo:long0")]}}
        for i in range(depth // 2):
            shared[f"demo:shared{i}"] = {"sounds": [self.alias(f"demo:shared{i + 1}")]}
            next_key = f"demo:long{i + 1}" if i + 1 < depth // 2 else "demo:shared0"
            shared[f"demo:long{i}"] = {"sounds": [self.alias(next_key)]}
        shared[f"demo:shared{depth // 2}"] = {"sounds": ["demo:bird"]}
        self.assertFalse(voices.available("demo:root", shared, self.hashes))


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

    def test_compiled_voice_getter_accepts_only_a_complete_same_namespace_event_graph(self):
        self.compile_fixture(SOURCES)
        jar = self.root / "alias.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for file in self.root.joinpath("demo").glob("*.class"):
                z.write(file, "demo/" + file.name)
            z.writestr("assets/demo/lang/en_us.json", '{"entity.demo.owl": "Owl"}')
            z.writestr("assets/demo/sounds.json", json.dumps({
                "bird.call": {"sounds": [{"type": "event", "name": "demo:sub.call"}]},
                "sub.call": {"sounds": [{"type": "event", "name": "demo:bird.file"}]},
                "bird.file": {"sounds": [{"name": "demo:bird"}]},
                "missing": {"sounds": [{"type": "event", "name": "demo:missing_child"}]},
            }))
            z.writestr("assets/demo/sounds/bird.ogg", b"synthetic membership marker")
        row, = port_goals.batch([{"jar": str(jar)}], with_sounds=True)["releases"]
        report = row["sounds"]
        self.assertEqual(voices.select(report["classes"], report["suggestions"]), {
            "demo:owl": {"hurt": "demo:bird.call", "death": "", "volume": 2.5}})
        self.assertEqual(set(report["classes"]["demo/OwlEntity"]["review"]), {"ambient"})
        self.assertFalse(report["classes"]["demo/BadEntity"]["supported"])
        # The generated selector is still the original event key. The native
        # pack resolves its definitions; the importer never emits audio bytes.
        policy = self.root / "sound-rules.json"
        policy.write_text(json.dumps(report["suggestions"]))
        (self.root / "Cargo.toml").touch()
        args = SimpleNamespace(jar=jar, mob_sounds=policy, json=False, port=self.root, check=False,
                               write=True, against=None, scenario=None, client_scenario=None, eat=False)
        voices.run(args)
        catalog = self.root / "resources/assets/demo/moddedmc/local_sounds.json"
        self.assertEqual(json.loads(catalog.read_bytes()), ["bird.call"])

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
