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
