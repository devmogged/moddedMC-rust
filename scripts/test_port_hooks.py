"""Offline Java hook and event discovery, including evidence that must stay out of rankings."""

import hashlib
import json
import re
import unittest
import zipfile
from pathlib import Path

import port_hooks
from port_test_fixture import JavaFixture

MIXIN = "org/spongepowered/asm/mixin"
NEO = "net/neoforged/neoforge/event/entity/player/PlayerInteractEvent"
FABRIC = "net/fabricmc/fabric/api/event/player/UseBlockCallback"
CANDIDATE = "moddedmc:interaction.on_pre_use_on_block"
SOURCES = {
    MIXIN + "/Mixin": """public @interface Mixin {
        Class<?>[] value(); String[] targets(); int priority();
    }""",
    MIXIN + "/injection/At": """public @interface At {
        String value(); String target(); int ordinal();
    }""",
    MIXIN + "/injection/Inject": """public @interface Inject {
        String[] method(); At[] at(); boolean cancellable(); boolean remap();
    }""",
    "demo/Logic": """
        import org.spongepowered.asm.mixin.Mixin;
        import org.spongepowered.asm.mixin.injection.*;
        @Mixin(value=String.class, targets="demo.Block", priority=890)
        class Logic {
            static { if (true) throw new AssertionError("do not initialize this class"); }
            @Inject(method={"tick(I)V", "tick()V"}, cancellable=true, remap=false,
                    at=@At(value="INVOKE", target="Ldemo/Owner;test()V", ordinal=2))
            private void before(int i) { Math.abs(i); }
        }""",
    "net/neoforged/bus/api/SubscribeEvent": """
        @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
        public @interface SubscribeEvent { boolean receiveCanceled(); }""",
    NEO: "public class PlayerInteractEvent { public static class RightClickBlock {} }",
    "net/minecraftforge/eventbus/api/IEventBus": """
        public interface IEventBus {
            <T> void addListener(java.util.function.Consumer<T> callback);
            void register(Object listener);
        }""",
    "net/minecraftforge/event/RegisterCommandsEvent": "public class RegisterCommandsEvent {}",
    "net/neoforged/neoforge/client/event/ClientTickEvent": "public class ClientTickEvent {}",
    "net/fabricmc/fabric/api/event/Event": "public interface Event<T> { void register(T callback); }",
    FABRIC: """public interface UseBlockCallback {
        net.fabricmc.fabric.api.event.Event<UseBlockCallback> EVENT = null;
        void use(String context);
    }""",
    "net/minecraft/core/Registry": "public class Registry { public static void register(String id) {} }",
    "demo/Handlers": """
        import net.neoforged.bus.api.SubscribeEvent;
        import net.neoforged.neoforge.event.entity.player.PlayerInteractEvent.RightClickBlock;
        import net.minecraftforge.eventbus.api.IEventBus;
        import net.minecraftforge.event.RegisterCommandsEvent;
        import net.fabricmc.fabric.api.event.Event;
        import net.fabricmc.fabric.api.event.player.UseBlockCallback;
        class Handlers {
            @SubscribeEvent(receiveCanceled=true) public void use(RightClickBlock event) {}
            @SubscribeEvent(receiveCanceled=false) public void client(
                net.neoforged.neoforge.client.event.ClientTickEvent event) {}
            void setup(IEventBus bus, Event<UseBlockCallback> dynamic, String arg) {
                bus.addListener((RegisterCommandsEvent event) -> arg.length());
                bus.register(this);
                UseBlockCallback.EVENT.register(text -> {});
                dynamic.register(text -> {});
                net.minecraft.core.Registry.register("demo");
            }
        }""",
}


class HookTest(JavaFixture):
    def test_mixed_pack_and_changed_side(self):
        self.compile_fixture(SOURCES)

        def release(name, classes, side):
            jar = self.root / (name + ".jar")
            with zipfile.ZipFile(jar, "w") as archive:
                for stem in classes:
                    path = "demo/" + stem + ".class"
                    archive.write(self.root / path, path)
                # The config can come after the mixin class.
                archive.writestr("demo.mixins.json", json.dumps({"package": "demo", side: ["Logic"]}))
                archive.writestr("META-INF/neoforge.mods.toml", "demo")
                archive.writestr("lib/nested.jar", b"ignored")
            return str(jar)

        old = release("old", ["Logic", "Handlers"], "client")
        new = release("new", ["Logic", "Handlers"], "mixins")
        extra = release("library", ["Handlers"], "mixins")
        result = port_hooks.report([dict(port="mods/demo", jar=new, against=old),
                                    dict(port="mods\\demo", jar=extra), dict(port="mods/second", jar=extra)])
        first, *_ = result["releases"]
        self.assertEqual(first["nested"], ["lib/nested.jar"])
        self.assertEqual(first["loaders"], ["neoforge"])
        mixin, = [h for h in first["hooks"] if h["kind"] == "mixin"]
        self.assertEqual(mixin["targets"], ["demo/Block.tick", "java/lang/String.tick"])
        self.assertEqual(mixin["mixin"]["priority"], 890)
        self.assertEqual(mixin["annotation"]["method"], ["tick(I)V", "tick()V"])
        self.assertIs(mixin["annotation"]["cancellable"], True)
        self.assertIs(mixin["annotation"]["remap"], False)
        self.assertEqual(mixin["annotation"]["at"][0]["ordinal"], 2)
        self.assertEqual(mixin["calls"], ["java/lang/Math.abs(I)I"])
        self.assertTrue(first["changes"]["removed"][0]["client_only"])
        self.assertFalse(first["changes"]["added"][0]["client_only"])
        self.assertEqual(len(first["changes"]["added"]), 1)
        block, = [group for group in result["candidates"] if group["candidate"] == CANDIDATE]
        self.assertEqual(block["ports"], {"mods/demo": 2, "mods/second": 2})
        self.assertEqual(block["targets"], sorted([NEO + "$RightClickBlock", FABRIC + ".EVENT"]))
        self.assertIn("cancellation", block["review"])
        targets = {row["target"] for row in result["targets"]}
        self.assertIn("net/minecraftforge/event/RegisterCommandsEvent", targets)
        self.assertFalse(any("client" in key or key == "java/lang/String" for key in targets))
        self.assertEqual(result["totals"]["unresolved"], 6)
        self.assertEqual(result["totals"]["client_only"], 3)
        self.assertIn("demo/Block.tick", {row["target"] for row in result["unmapped"]})
        self.assertEqual(result["registration_shapes"][0]["methods"], 2)
        port_hooks.select(result["releases"], [CANDIDATE])
        selected = port_hooks.rank(result["releases"])
        self.assertEqual(selected["candidates"], [block])
        self.assertFalse(selected["unmapped"])
        self.assertFalse(selected["registration_shapes"])

    def test_corpus_verifies_the_cached_file_and_accounts_for_missing_releases(self):
        jar = self.root / "sample.jar"
        jar.write_bytes(b"data")
        digest = hashlib.sha512(b"data").hexdigest()
        manifest = self.root / "index.tsv"
        manifest.write_text(f"file\tslug\tsha512\nsample.jar\tdemo\t{digest}\nsecond.jar\textra\t{digest}\n")
        rows, missing = port_hooks.corpus_entries(manifest, self.root)
        self.assertEqual(rows, [dict(jar=str(jar), port="demo")])
        self.assertEqual(missing, ["extra"])
        jar.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum"):
            port_hooks.corpus_entries(manifest, self.root)
        manifest.write_text(f"file\tslug\tsha512\n../sample.jar\tdemo\t{digest}\n")
        with self.assertRaisesRegex(ValueError, "invalid frozen"):
            port_hooks.corpus_entries(manifest, self.root)

    def test_candidate_calls_exist_in_the_public_interface(self):
        abi = (Path(__file__).resolve().parents[1] / "api/src/abi.rs").read_text(encoding="utf-8")
        for candidate in {group["candidate"] for group in port_hooks.aliases().values()}:
            key, function = candidate.split(".")
            self.assertIn(f'"{key}"', abi)
            name = "".join(word.capitalize() for word in key.split(":")[1].split("_"))
            tables = re.findall(r"pub struct " + name + r"V\d+ \{(.*?)\n\}", abi, re.S)
            self.assertTrue(any("pub " + function + ":" in table for table in tables), candidate)


if __name__ == "__main__":
    unittest.main()