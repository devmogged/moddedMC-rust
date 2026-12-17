"""Direct NeoForge registry, codec and absent-component source controls without class loading."""

import zipfile

import port_factories
from port_factory_components import TYPE
from port_factory_named_sources import NEO
from port_test_fixture import JavaFixture


class DeferredComponentSources(JavaFixture):
    def assemble(self):
        self.compile_fixture({
            "net/minecraft/core/Registry": "public class Registry {}",
            "net/minecraft/core/registries/BuiltInRegistries": """
                public class BuiltInRegistries {
                    public static final net.minecraft.core.Registry DATA_COMPONENT_TYPE = null;
                    public static final net.minecraft.core.Registry OTHER = null;
                }""",
            "com/mojang/serialization/Codec": """
                public interface Codec {
                    com.mojang.serialization.codecs.PrimitiveCodec INT = null;
                    static Codec intRange(int low, int high) { throw new AssertionError(); }
                }""",
            "com/mojang/serialization/codecs/PrimitiveCodec": """
                public interface PrimitiveCodec extends com.mojang.serialization.Codec {}
                """,
            "net/minecraft/util/StringRepresentable": """
                public interface StringRepresentable {
                    class EnumCodec implements com.mojang.serialization.Codec {}
                }""",
            "net/minecraft/network/codec/StreamCodec": "public interface StreamCodec {}",
            "net/minecraft/world/item/ItemStack": """
                public class ItemStack {
                    public <T> T getOrDefault(java.util.function.Supplier<?> component, T fallback) {
                        throw new AssertionError();
                    }
                }""",
            TYPE: """
                import com.mojang.serialization.Codec;
                import net.minecraft.network.codec.StreamCodec;
                public class DataComponentType {
                    public static class Builder {
                        public Builder persistent(Codec c) { throw new AssertionError(); }
                        public Builder networkSynchronized(StreamCodec c) { throw new AssertionError(); }
                        public DataComponentType build() { throw new AssertionError(); }
                    }
                }""",
            NEO: """
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                import net.minecraft.core.component.DataComponentType;
                public class DeferredRegister {
                    public static DeferredRegister create(Registry root, String namespace) { throw new AssertionError(); }
                    public DeferredHolder register(String name, Supplier<DataComponentType> body) { throw new AssertionError(); }
                }""",
            NEO.rsplit("/", 1)[0] + "/DeferredHolder": """
                public class DeferredHolder implements java.util.function.Supplier<Object> {
                    public Object get() { throw new AssertionError(); }
                }""",
            "other/Dependency": """
                public class Dependency {
                    public static final net.minecraft.network.codec.StreamCodec OUTSIDE = null;
                }""",
            "demo/Components": """
                import java.util.function.Supplier;
                import com.mojang.serialization.Codec;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.core.registries.BuiltInRegistries;
                import net.minecraft.network.codec.StreamCodec;
                import net.neoforged.neoforge.registries.*;
                public class Components {
                    static final Codec LOCAL = null;
                    static final net.minecraft.util.StringRepresentable.EnumCodec ENUM = null;
                    static final StreamCodec LOCAL_WIRE = null;
                    static Codec MUTABLE = null;
                    static Codec choose() { throw new AssertionError(); }
                    static final DeferredRegister REAL = DeferredRegister.create(BuiltInRegistries.DATA_COMPONENT_TYPE, "demo");
                    static final DeferredRegister WRONG = DeferredRegister.create(BuiltInRegistries.OTHER, "demo");
                    static final DeferredHolder LOCAL_AND_EXTERNAL = REAL.register("separate_names", () ->
                        new DataComponentType.Builder().persistent(LOCAL).networkSynchronized(other.Dependency.OUTSIDE).build());
                    static final Supplier<?> LOCAL_ONLY = REAL.register("only_local", () ->
                        new DataComponentType.Builder().persistent(LOCAL).networkSynchronized(LOCAL_WIRE).build());
                    static final Supplier<?> STANDARD_REFERENCE = REAL.register("primitive_read", () ->
                        new DataComponentType.Builder().persistent(Codec.INT).build());
                    static final Supplier<?> UNSEALED_CODEC = REAL.register("mutable_codec", () ->
                        new DataComponentType.Builder().persistent(MUTABLE).build());
                    static final Supplier<?> COMPUTED = REAL.register("computed", () ->
                        new DataComponentType.Builder().persistent(choose()).build());
                    static Supplier<?> UNSEALED_ENTRY = REAL.register("mutable_entry", () ->
                        new DataComponentType.Builder().persistent(LOCAL).build());
                    static final Supplier<?> RANGE = REAL.register("bounded", () ->
                        new DataComponentType.Builder().persistent(Codec.intRange(-2, 5)).build());
                    static final Supplier<?> REVERSED = REAL.register("reversed", () ->
                        new DataComponentType.Builder().persistent(Codec.intRange(5, -2)).build());
                    static final Supplier<?> CHOSEN = REAL.register("enum_source", () ->
                        new DataComponentType.Builder().persistent(ENUM).build());
                    static final DeferredHolder OTHER = WRONG.register("wrong_registry", () ->
                        new DataComponentType.Builder().persistent(LOCAL).build());
                }""",
            "demo/Consumer": """
                import net.minecraft.world.item.ItemStack;
                public class Consumer {
                    public static boolean literalBoolean(ItemStack stack) {
                        return stack.getOrDefault(Components.LOCAL_AND_EXTERNAL, true);
                    }
                    public int literalInteger(ItemStack stack) {
                        return stack.getOrDefault(Components.LOCAL_ONLY, -17);
                    }
                    private int externalFallback() { throw new AssertionError(); }
                    public int computed(ItemStack stack) {
                        return stack.getOrDefault(Components.LOCAL_ONLY, externalFallback());
                    }
                    public int altered(ItemStack stack) {
                        return stack.getOrDefault(Components.LOCAL_ONLY, 1) + 1;
                    }
                    public boolean wrongRegistry(ItemStack stack) {
                        return stack.getOrDefault(Components.OTHER, true);
                    }
                }""",
        })

    def jar(self, *, mixed=False):
        jar = self.root / "trial.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in sorted(self.root.rglob("*.class")):
                name = path.relative_to(self.root).as_posix()
                if not name.startswith(("other/", "com/mojang/")):
                    archive.write(path, name)
            archive.writestr("META-INF/neoforge.mods.toml", 'modLoader="javafml"\n')
            if mixed:
                archive.writestr("fabric.mod.json", "{}")
        return jar

    def test_direct_registry_does_not_promote_external_or_mutable_fields(self):
        self.assemble()
        data, _ = port_factories.scan(self.jar())
        self.assertEqual(len(data["factories"]), 10)
        rows = {r["id"]: r for r in data["component_codec_fields"]}
        self.assertEqual(sorted(rows), ["demo:bounded", "demo:enum_source", "demo:only_local",
                                        "demo:primitive_read", "demo:separate_names"])
        self.assertEqual(rows["demo:bounded"]["codecs"]["persistent"]["arguments"], [-2, 5])
        self.assertIn("unresolved", rows["demo:bounded"]["codecs"]["persistent"])
        self.assertIn("sha256", rows["demo:enum_source"]["codecs"]["persistent"])
        self.assertTrue(all(r["registration"] == "neoforge_deferred_register" for r in rows.values()))
        split = rows["demo:separate_names"]
        self.assertEqual(split["field"][1], "LOCAL_AND_EXTERNAL")
        self.assertIn("sha256", split["codecs"]["persistent"])
        self.assertIn("unresolved", split["codecs"]["network"])
        self.assertNotIn("sha256", split["codecs"]["network"])
        self.assertIn("sha256", rows["demo:only_local"]["codecs"]["network"])
        self.assertIn("PrimitiveCodec", rows["demo:primitive_read"]["codecs"]["persistent"]["field"][2])
        self.assertIn("unresolved", rows["demo:primitive_read"]["codecs"]["persistent"])
        self.assertEqual({read["method"][1]: read["absent"] for r in rows.values()
                          for read in r.get("literal_read_defaults", ())},
                         {"literalBoolean": True, "literalInteger": -17})
        self.assertIs(split["literal_read_defaults"][0]["absent"], True)
        mixed, _ = port_factories.scan(self.jar(mixed=True))
        self.assertNotIn("component_codec_fields", mixed)
        self.assertEqual(mixed["factories"], data["factories"])
