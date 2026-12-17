"""Explicit codec fields are not computed codecs, wire format or native bindings."""

import zipfile

import port_factories
from port_factory_components import TYPE
from port_test_fixture import JavaFixture


class ComponentCodecFields(JavaFixture):
    def test_resolve_only_fields_consumed_by_literal_builder(self):
        self.compile_fixture({
            "net/minecraft/core/Registry": "public class Registry {}",
            "net/minecraft/core/registries/BuiltInRegistries": """
                public class BuiltInRegistries {
                    public static final net.minecraft.core.Registry DATA_COMPONENT_TYPE = null;
                }""",
            "com/mojang/serialization/Codec": "public interface Codec {}",
            "net/minecraft/network/codec/StreamCodec": "public interface StreamCodec {}",
            TYPE: """
                import com.mojang.serialization.Codec;
                import net.minecraft.network.codec.StreamCodec;
                public interface DataComponentType {
                    static Builder builder() { throw new AssertionError(); }
                    class Builder {
                        public Builder persistent(Codec c) { throw new AssertionError(); }
                        public Builder networkSynchronized(StreamCodec c) { throw new AssertionError(); }
                        public Builder cacheEncoding() { throw new AssertionError(); }
                        public DataComponentType build() { throw new AssertionError(); }
                    }
                }""",
            "example/Payload": """
                import com.mojang.serialization.Codec;
                import net.minecraft.network.codec.StreamCodec;
                public class Payload {
                    public static final Codec FORMAT = null;
                    public static final StreamCodec WIRE = null;
                    public static Codec mutable = null;
                    public static Codec current() { throw new AssertionError(); }
                }""",
            "example/Components": """
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.core.registries.BuiltInRegistries;
                public class Components {
                    interface Api { Names create(Registry r, String ns); }
                    interface Names { Entry register(String id, Supplier<DataComponentType> supplier); }
                    interface Entry {}
                    static Api api = null;
                    static final Names COMPONENTS = api.create(BuiltInRegistries.DATA_COMPONENT_TYPE, "example");
                    static final Entry PIPELINE = COMPONENTS.register("different_name", () ->
                        DataComponentType.builder().persistent(Payload.FORMAT).cacheEncoding()
                            .networkSynchronized(Payload.WIRE).build());
                    static final Entry LOCAL = COMPONENTS.register("persisted", () ->
                        DataComponentType.builder().persistent(Payload.FORMAT).build());
                    static final Entry WIRE_ONLY = COMPONENTS.register("network", () ->
                        DataComponentType.builder().networkSynchronized(Payload.WIRE).build());
                    static final Entry COMPUTED = COMPONENTS.register("computed", () ->
                        DataComponentType.builder().persistent(Payload.current()).build());
                    static final Entry MUTABLE = COMPONENTS.register("mutable", () ->
                        DataComponentType.builder().persistent(Payload.mutable).build());
                    static final Entry DUPLICATE_FLAG = COMPONENTS.register("duplicate", () ->
                        DataComponentType.builder().persistent(Payload.FORMAT).persistent(Payload.FORMAT).build());
                }""",
        })
        jar = self.root / "components.jar"
        for omit in (False, True):
            with zipfile.ZipFile(jar, "w") as archive:
                for file in sorted(self.root.rglob("*.class")):
                    name = file.relative_to(self.root).as_posix()
                    if not omit or name != "example/Payload.class":
                        archive.write(file, name)
            data, _ = port_factories.scan(jar)
            self.assertEqual(len(data["factories"]), 6)
            if omit:
                self.assertNotIn("component_codec_fields", data)
                continue
            rows = {r["id"]: r for r in data["component_codec_fields"]}
            self.assertEqual(sorted(rows), ["example:different_name", "example:network", "example:persisted"])
            self.assertEqual(rows["example:different_name"]["field"][1], "PIPELINE")
            self.assertTrue(rows["example:different_name"]["cache_encoding"])
            self.assertEqual({k: v["field"][1] for k, v in rows["example:different_name"]["codecs"].items()},
                             {"persistent": "FORMAT", "network": "WIRE"})
            self.assertEqual(list(rows["example:network"]["codecs"]), ["network"])
            self.assertEqual(list(rows["example:persisted"]["codecs"]), ["persistent"])
            self.assertTrue(all("constructor" not in r for r in data["factories"]))
