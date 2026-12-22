"""Keep source namespace binding distinct from a mutable registry's last store."""

import zipfile

import port_items
from port_jar import Release
from port_test_fixture import JavaFixture


class RegistryOwnership(JavaFixture):
    def test_reassigned_holder_does_not_relabel_item_or_block_factories(self):
        self.compile_fixture({
            "net/neoforged/neoforge/registries/DeferredItem": "public final class DeferredItem {}",
            "net/neoforged/neoforge/registries/DeferredRegister": """
                public class DeferredRegister {
                    public static Items createItems(String namespace) { throw new AssertionError(); }
                    public static Blocks createBlocks(String namespace) { throw new AssertionError(); }
                    public static final class Items {
                        public DeferredItem registerSimpleItem(String name) { throw new AssertionError(); }
                    }
                    public static final class Blocks {}
                }
            """,
            "fixture/Registries": """
                import net.neoforged.neoforge.registries.DeferredRegister;
                public class Registries {
                    static DeferredRegister.Items REUSED = DeferredRegister.createItems("early");
                    static Object BEFORE = REUSED.registerSimpleItem("before");
                    static final DeferredRegister.Items STABLE = DeferredRegister.createItems("fixture");
                    static Object UNRELATED = STABLE.registerSimpleItem("stable");
                    static DeferredRegister.Items INDIRECT = DeferredRegister.createItems("initial");
                    static DeferredRegister.Blocks CHANGED = DeferredRegister.createBlocks("early");
                    static final DeferredRegister.Blocks FIXED = DeferredRegister.createBlocks("fixture");
                    static {
                        REUSED = DeferredRegister.createItems("late");
                        INDIRECT = replacement();
                        CHANGED = DeferredRegister.createBlocks("late");
                    }
                    static Object AFTER = REUSED.registerSimpleItem("after");
                    static Object AFTER_INDIRECT = INDIRECT.registerSimpleItem("after_indirect");
                    static DeferredRegister.Items replacement() { throw new AssertionError(); }
                }
            """,
        })
        jar = self.root / "registries.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in sorted(self.root.rglob("*.class")):
                archive.write(path, path.relative_to(self.root))
        reader = port_items.Registrations()
        Release(jar, reader, normalize=False)
        owner = "fixture/Registries"
        item_type = f"L{port_items.NEO}$Items;"
        block_type = f"L{port_items.NEO}$Blocks;"
        for mode in ((), ("--tables",)):
            with self.subTest(reader=mode):
                methods = next(port_items.method_groups([reader], *mode))
                self.assertEqual(list(port_items.declarations(methods)),
                                 [("fixture", "stable", None, [])])
                self.assertEqual(port_items.registries(methods, "ITEM"),
                                 {(owner, "STABLE", item_type): "fixture"})
                self.assertEqual(port_items.registries(methods, "BLOCK"),
                                 {(owner, "FIXED", block_type): "fixture"})
