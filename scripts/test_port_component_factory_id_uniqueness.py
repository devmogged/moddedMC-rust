"""A final component holder does not prove a unique registration ID."""
import unittest
import zipfile

import port_factories
from port_factory_components import ROOT, TYPE
from port_factory_named_sources import DEFERRED, NEO, REGISTER, REGISTRY, STRING, SUPPLIER, literal_registration_sites
from port_test_fixture import JavaFixture


class ComponentFactoryLiteralIds(JavaFixture):
    def test_only_unique_typed_registry_literal_ids_get_codec_evidence(self):
        self.compile_fixture({
            "net/minecraft/core/Registry": "public class Registry {}",
            "net/minecraft/core/registries/BuiltInRegistries": """
                public class BuiltInRegistries {
                    public static final net.minecraft.core.Registry DATA_COMPONENT_TYPE = null;
                }""",
            "com/mojang/serialization/Codec": "public interface Codec {}",
            TYPE: """
                import com.mojang.serialization.Codec;
                public interface DataComponentType {
                    static Builder builder() { throw new AssertionError(); }
                    class Builder {
                        public Builder persistent(Codec codec) { throw new AssertionError(); }
                        public DataComponentType build() { throw new AssertionError(); }
                    }
                }""",
            "fixture/Components": """
                import java.util.function.Supplier;
                import com.mojang.serialization.Codec;
                import net.minecraft.core.Registry;
                import net.minecraft.core.component.DataComponentType;
                import net.minecraft.core.registries.BuiltInRegistries;
                public class Components {
                    interface Api { Names create(Registry registry, String namespace); }
                    interface Names {
                        Entry register(String id, Supplier<DataComponentType> supplier);
                        Entry lookup(String id, Supplier<DataComponentType> supplier);
                    }
                    interface Entry {}
                    static final Codec CODEC = null;
                    static Api api = null;
                    static final Names COMPONENTS = api.create(BuiltInRegistries.DATA_COMPONENT_TYPE, "fixture");
                    static final Names OTHER_NAMESPACE = api.create(BuiltInRegistries.DATA_COMPONENT_TYPE, "other");
                    static final Entry DISCARDED = COMPONENTS.register("discarded", () ->
                        DataComponentType.builder().persistent(CODEC).build());
                    static final Entry OPAQUE = COMPONENTS.register("opaque", () ->
                        DataComponentType.builder().persistent(CODEC).build());
                    static final Entry UNIQUE = COMPONENTS.register("unique", () ->
                        DataComponentType.builder().persistent(CODEC).build());
                    static final Entry OTHER = OTHER_NAMESPACE.register("discarded", () ->
                        DataComponentType.builder().persistent(CODEC).build());
                    static final Supplier<DataComponentType> UNREAD_SUPPLIER = Components::unresolved;
                    static {
                        COMPONENTS.register("discarded", Components::unresolved);
                        COMPONENTS.register("opaque", UNREAD_SUPPLIER);
                        COMPONENTS.lookup("unique", UNREAD_SUPPLIER);
                    }
                    static DataComponentType unresolved() { throw new AssertionError("not executed"); }
                }""",
        })
        jar = self.root / "components.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in sorted(self.root.rglob("*.class")):
                archive.write(path, path.relative_to(self.root).as_posix())
        report, _ = port_factories.scan(jar)
        by_id = {row["id"]: row for row in report["component_codec_fields"]}
        self.assertEqual(sorted(by_id), ["fixture:unique", "other:discarded"])
        self.assertEqual(by_id["fixture:unique"]["field"][1], "UNIQUE")
        self.assertEqual(by_id["other:discarded"]["field"][1], "OTHER")
        self.assertEqual(by_id["fixture:unique"]["codecs"]["persistent"]["field"][1], "CODEC")

class DeferredLiteralIds(unittest.TestCase):
    def test_counts_discarded_deferred_fixture_site_without_a_supplier_body(self):
        owner = "fixture/Deferred"
        caller = (owner, "<clinit>", "()V")
        root = (owner, "COMPONENTS", DEFERRED)
        methods = {
            (owner, "<fields>", "-"): [("STATIC", "COMPONENTS", DEFERRED)],
            caller: [("STATIC",), ROOT, ("STRING", "fixture"),
                     ("INVOKESTATIC", NEO, "create", f"({REGISTRY}{STRING}){DEFERRED}"),
                     ("PUTSTATIC", *root), ("GETSTATIC", *root), ("STRING", "direct"),
                     ("GETSTATIC", owner, "UNRESOLVED", SUPPLIER),
                     ("INVOKEVIRTUAL", *REGISTER), ("POP",), ("RETURN",)],
        }
        self.assertEqual(list(literal_registration_sites(methods, {}, ROOT, deferred=True)),
                         [(caller, 6, "fixture:direct")])
        self.assertEqual(list(literal_registration_sites(methods, {}, ROOT)), [])
