"""Compiled NeoForge registration and resource-key controls; inspect without loading classes."""

import zipfile

import port_factories
from port_factory_serializers import NEO, SERIALIZER
from port_test_fixture import JavaFixture


def consumer_class(name, root, preferred, fallback):
    return f"""
        import net.minecraft.core.*;
        import net.minecraft.network.syncher.*;
        public class {name} extends BaseMob {{
            static final EntityDataAccessor<Holder> VARIANT = SynchedEntityData.defineId({name}.class, Data.FIELD);
            protected void defineSynchedData(SynchedEntityData.Builder b) {{
                super.defineSynchedData(b);
                RegistryAccess access = registryAccess();
                Registry variants = access.registryOrThrow(Keys.{root});
                b.define(VARIANT, variants.getHolder(Defaults.{preferred}).or(variants::{fallback}).orElseThrow());
            }}
        }}"""


class SerializerHolderFields(JavaFixture):
    def fixture(self, contender=None):
        self.compile_fixture({
            "net/minecraft/core/Registry": """
                import java.util.Optional;
                import net.minecraft.resources.ResourceKey;
                public interface Registry {
                    Optional<Holder> getHolder(ResourceKey key);
                    Optional<Holder> getAny();
                    Optional<Holder> getOther();
                }""",
            "net/minecraft/core/Holder": "public class Holder {}",
            "net/minecraft/core/RegistryAccess": """
                import net.minecraft.resources.ResourceKey;
                public interface RegistryAccess { Registry registryOrThrow(ResourceKey key); }
                """,
            "net/minecraft/network/syncher/EntityDataAccessor": "public class EntityDataAccessor<T> {}",
            "net/minecraft/network/syncher/SynchedEntityData": """
                public class SynchedEntityData {
                    public static <T> EntityDataAccessor<T> defineId(Class<?> owner, EntityDataSerializer<T> ser) {
                        throw new AssertionError();
                    }
                    public static class Builder {
                        public <T> Builder define(EntityDataAccessor<T> field, T value) { throw new AssertionError(); }
                    }
                }""",
            "net/minecraft/resources/ResourceLocation": """
                public class ResourceLocation {
                    public static ResourceLocation fromNamespaceAndPath(String ns, String key) { throw new AssertionError(); }
                }""",
            "net/minecraft/resources/ResourceKey": """
                public class ResourceKey {
                    public static ResourceKey createRegistryKey(ResourceLocation id) { throw new AssertionError(); }
                    public static ResourceKey create(ResourceKey root, ResourceLocation id) { throw new AssertionError(); }
                }""",
            "net/minecraft/network/codec/StreamCodec": "public interface StreamCodec {}",
            "net/minecraft/network/codec/ByteBufCodecs": """
                import net.minecraft.resources.ResourceKey;
                public interface ByteBufCodecs {
                    static StreamCodec holder(ResourceKey key, StreamCodec c) { throw new AssertionError(); }
                }""",
            SERIALIZER: """
                import net.minecraft.network.codec.StreamCodec;
                public interface EntityDataSerializer<T> {
                    static <T> EntityDataSerializer<T> forValueType(StreamCodec c) { throw new AssertionError(); }
                }""",
            NEO: """
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                public class DeferredRegister {
                    public static DeferredRegister create(Registry r, String ns) { throw new AssertionError(); }
                    public DeferredHolder register(String id, Supplier<?> supplier) { throw new AssertionError(); }
                }""",
            NEO.rsplit("/", 1)[0] + "/DeferredHolder": """
                public class DeferredHolder implements java.util.function.Supplier<Object> {
                    public Object get() { throw new AssertionError(); }
                }""",
            NEO.rsplit("/", 1)[0] + "/NeoForgeRegistries": """
                import net.minecraft.core.Registry;
                public class NeoForgeRegistries {
                    public static final Registry ENTITY_DATA_SERIALIZERS = null;
                    public static final Registry OTHER_SERIALIZERS = null;
                }""",
            "demo/Hook": """
                import java.util.function.Supplier;
                import net.neoforged.neoforge.registries.*;
                import net.minecraft.network.syncher.EntityDataSerializer;
                public class Hook {
                    static final DeferredRegister SERIALIZERS = DeferredRegister.create(NeoForgeRegistries.ENTITY_DATA_SERIALIZERS, "demo");
                    static final DeferredRegister OTHER = DeferredRegister.create(NeoForgeRegistries.OTHER_SERIALIZERS, "demo");
                    static Supplier<?> wrapper(String id, Supplier<EntityDataSerializer> src) { return terminal(id, src); }
                    static Supplier<?> terminal(String id, Supplier<EntityDataSerializer> src) { return SERIALIZERS.register(id, src); }
                    static Supplier<?> other(String id, Supplier<EntityDataSerializer> src) { return OTHER.register(id, src); }
                }""",
            "demo/Keys": """
                import net.minecraft.resources.*;
                public class Keys {
                    public static ResourceKey SOURCE = make("actual_registry");
                    public static ResourceKey UNUSED = make("unrelated_registry");
                    private static ResourceKey make(String id) {
                        return ResourceKey.createRegistryKey(ResourceLocation.fromNamespaceAndPath("demo", id));
                    }
                }""",
            "demo/KeyWriter": """
                import net.minecraft.resources.ResourceKey;
                public class KeyWriter extends Keys {
                    public static void change() { KeyWriter.SOURCE = Keys.UNUSED; }
                }""",
            "demo/Data": """
                import net.minecraft.core.Holder;
                import net.minecraft.network.syncher.EntityDataSerializer;
                import net.minecraft.network.codec.*;
                public class Data {
                    public static final StreamCodec DIRECT = null;
                    public static final StreamCodec CHOSEN = ByteBufCodecs.holder(Keys.SOURCE, DIRECT);
                    public static final EntityDataSerializer<Holder> FIELD = EntityDataSerializer.forValueType(CHOSEN);
                    public static EntityDataSerializer MUTABLE = EntityDataSerializer.forValueType(CHOSEN);
                    /*STORED_SUPPLIER*/
                    public static void init() {
                        Hook.wrapper("serializer_spelling", () -> FIELD);
                        Hook.wrapper("mutable", () -> MUTABLE);
                        Hook.other("wrong_root", () -> FIELD);
                        /*SECOND_REGISTRATION*/
                    }
                }""".replace("/*STORED_SUPPLIER*/", "" if contender is None else """
                    static final java.util.function.Supplier<EntityDataSerializer> STORED = () -> FIELD;
                """).replace("/*SECOND_REGISTRATION*/", "" if contender is None else
                             f'Hook.{contender[0]}("{contender[1]}", STORED);'),
            "demo/BaseMob": """
                import net.minecraft.core.RegistryAccess;
                import net.minecraft.network.syncher.SynchedEntityData;
                public class BaseMob {
                    public RegistryAccess registryAccess() { throw new AssertionError(); }
                    protected void defineSynchedData(SynchedEntityData.Builder b) {}
                }""",
            "demo/Defaults": """
                import net.minecraft.resources.*;
                public class Defaults {
                    static final ResourceKey PREFERRED = make("preserved");
                    static final ResourceKey ALIAS = PREFERRED;
                    static final ResourceKey WRONG = ResourceKey.create(Keys.UNUSED,
                        ResourceLocation.fromNamespaceAndPath("other", "preserved"));
                    private static ResourceKey make(String id) {
                        return ResourceKey.create(Keys.SOURCE, ResourceLocation.fromNamespaceAndPath("other", id));
                    }
                }""",
            "demo/Consumer": consumer_class("Consumer", "SOURCE", "ALIAS", "getAny"),
            "demo/WrongRegistry": consumer_class("WrongRegistry", "UNUSED", "ALIAS", "getAny"),
            "demo/WrongDefault": consumer_class("WrongDefault", "SOURCE", "WRONG", "getAny"),
            "demo/WrongFallback": consumer_class("WrongFallback", "SOURCE", "ALIAS", "getOther"),
        })

    def archive(self, *, include_writer=False, target=True, fabric=False):
        jar = self.root / "fixture.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in sorted(self.root.rglob("*.class")):
                if include_writer or path.name != "KeyWriter.class":
                    archive.write(path, path.relative_to(self.root))
            archive.writestr("META-INF/neoforge.mods.toml", 'modLoader="javafml"\n')
            if fabric:
                archive.writestr("fabric.mod.json", "{}")
            archive.writestr("data/demo/demo/unrelated_registry/wrong.json", "{}")
            if target:
                archive.writestr("data/other/demo/actual_registry/preserved.json", "{}")
        return jar

    def test_source_initial_key_preserves_distinct_names(self):
        self.fixture()
        data, _ = port_factories.scan(self.archive())
        [row] = data["serializer_holder_fields"]
        self.assertEqual(row["id"], "demo:serializer_spelling")
        self.assertEqual(row["initial_holder_registry"], "demo:actual_registry")
        self.assertEqual(list(row["packaged_entries"]), ["other:preserved"])
        self.assertEqual(row["stream"][1], "CHOSEN")
        self.assertTrue(row["mutable_key"])
        [use] = row["consumers"]
        self.assertEqual(use["entity_class"], "demo/Consumer")
        self.assertEqual(use["preferred"], "other:preserved")
        self.assertEqual(use["preferred_alias"][1], "PREFERRED")
        self.assertEqual(use["fallback"]["operation"][1], "getAny")
        self.assertEqual(use["fallback"]["order"], "unresolved")
        self.assertEqual({r["path"] for r in data["factories"]}, {"mutable", "serializer_spelling", "wrong_root"})

    def stored_supplier_report(self, route, path):
        self.fixture((route, path))
        data, _ = port_factories.scan(self.archive())
        self.assertEqual(len(data["factories"]), 3)
        self.assertEqual({r["path"] for r in data["factories"]},
                         {"mutable", "serializer_spelling", "wrong_root"})
        return data

    def test_duplicate_literal_on_proven_wrapper_or_terminal_is_ambiguous(self):
        for route in ("wrapper", "terminal"):
            with self.subTest(route=route):
                data = self.stored_supplier_report(route, "serializer_spelling")
                self.assertNotIn("serializer_holder_fields", data)

    def test_distinct_literal_or_other_root_keeps_proven_serializer(self):
        for route, path in (("wrapper", "different_name"), ("other", "serializer_spelling")):
            with self.subTest(route=route, path=path):
                data = self.stored_supplier_report(route, path)
                [row] = data["serializer_holder_fields"]
                self.assertEqual(row["id"], "demo:serializer_spelling")
                self.assertEqual(row["initial_holder_registry"], "demo:actual_registry")
                self.assertEqual([use["entity_class"] for use in row["consumers"]], ["demo/Consumer"])

    def test_untracked_writer_absent_data_and_mixed_loader_decline(self):
        self.fixture()
        for changes in ({"include_writer": True}, {"target": False}, {"fabric": True}):
            with self.subTest(changes=changes):
                data, _ = port_factories.scan(self.archive(**changes))
                self.assertNotIn("serializer_holder_fields", data)
                self.assertEqual(len(data["factories"]), 3)
