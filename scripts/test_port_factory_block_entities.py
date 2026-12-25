"""Real Java factory topology and negative controls; no classes are loaded at runtime."""

import zipfile
from unittest import TestCase

import port_factories
import port_factory_block_entities as entities
from port_test_fixture import JavaFixture


class FabricSidedItemAdapter(TestCase):
    def test_adapter_keeps_exact_factory_type_and_queried_direction(self):
        lookup = "net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup"
        storage = "net/fabricmc/fabric/api/transfer/v1/item/ContainerStorage"
        block_type = entities.TYPE
        direction = "Lnet/minecraft/core/Direction;"
        predicate = "Ljava/util/function/Predicate;"
        function = "Ljava/util/function/Function;"
        args = predicate + function * 2
        adapter = ("trial/Fabric", "bind", f"({args}L{block_type};)V")
        forward = (adapter[0], "find", f"({args}L{entities.ENTITY};{direction})"
                   "Lnet/fabricmc/fabric/api/transfer/v1/storage/Storage;")
        item_lookup = [
            ("INSTANCE",),
            ("GETSTATIC", "net/fabricmc/fabric/api/transfer/v1/item/ItemStorage", "SIDED", f"L{lookup};"),
            ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "3"),
            ("LAMBDA", "find", f"({args})L{lookup}$BlockEntityApiProvider;", "STATIC", *forward),
            ("INT", "1"), ("ARRAY", block_type), ("DUP",), ("INT", "0"), ("LOAD", "4"), ("AASTORE",),
            ("INVOKEINTERFACE", lookup, "registerForBlockEntities",
             f"(L{lookup}$BlockEntityApiProvider;[L{block_type};)V"),
            ("RETURN",),
        ]
        call = ("INVOKEINTERFACE", function[1:-1], "apply", "(Ljava/lang/Object;)Ljava/lang/Object;")
        guarded = [
            ("STATIC",), ("LOAD", "0"), ("LOAD", "3"),
            ("INVOKEINTERFACE", predicate[1:-1], "test", "(Ljava/lang/Object;)Z"), ("IFEQ", "16"),
            ("LOAD", "1"), ("LOAD", "3"), call, ("CHECKCAST", entities.ENTITY), ("STORE", "5"),
            ("LOAD", "2"), ("LOAD", "5"), call, ("CHECKCAST", "net/minecraft/world/Container"),
            ("LOAD", "4"), ("INVOKESTATIC", storage, "of",
                            f"(Lnet/minecraft/world/Container;{direction})L{storage};"),
            ("ARETURN",), ("ACONST_NULL",), ("ARETURN",),
        ]
        self.assertTrue(entities.fabric_item_storage_adapter({adapter: item_lookup, forward: guarded}, adapter))
        wrong_face = guarded.copy()
        wrong_face[14] = ("ACONST_NULL",)
        self.assertFalse(entities.fabric_item_storage_adapter({adapter: item_lookup, forward: wrong_face}, adapter))
        wrong_holder = item_lookup.copy()
        wrong_holder[10] = ("ACONST_NULL",)
        self.assertFalse(entities.fabric_item_storage_adapter({adapter: wrong_holder, forward: guarded}, adapter))
        unguarded = guarded.copy()
        unguarded[4] = ("IFEQ", "11")
        self.assertFalse(entities.fabric_item_storage_adapter({adapter: item_lookup, forward: unguarded}, adapter))


class LocalServiceFactories(JavaFixture):
    def fixture(self):
        self.compile_fixture({
            "net/minecraft/core/Registry": "public class Registry {}",
            "net/minecraft/core/DefaultedRegistry": "public class DefaultedRegistry extends Registry {}",
            "net/minecraft/core/BlockPos": "public class BlockPos {}",
            "net/minecraft/core/registries/BuiltInRegistries": """
                public class BuiltInRegistries {
                    public static final net.minecraft.core.DefaultedRegistry BLOCK = null;
                    public static final net.minecraft.core.Registry BLOCK_ENTITY_TYPE = null;
                }""",
            entities.BLOCK: "public class Block {}",
            entities.ENTITY: "public class BlockEntity {}",
            "net/minecraft/world/level/block/state/BlockState": "public class BlockState {}",
            "com/mojang/datafixers/types/Type": "public class Type {}",
            entities.TYPE: """
                import net.minecraft.core.BlockPos;
                import net.minecraft.world.level.block.Block;
                import net.minecraft.world.level.block.state.BlockState;
                import com.mojang.datafixers.types.Type;
                public class BlockEntityType {
                    public interface BlockEntitySupplier { BlockEntity create(BlockPos pos, BlockState state); }
                    public static class Builder {
                        public static Builder of(BlockEntitySupplier s, Block... blocks) { throw new AssertionError(); }
                        public BlockEntityType build(Type t) { throw new AssertionError(); }
                    }
                }""",
            "trial/Storage": """
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                import net.minecraft.core.registries.BuiltInRegistries;
                import net.minecraft.world.level.block.Block;
                import net.minecraft.world.level.block.entity.BlockEntityType;
                public class Storage {
                    public interface Entry<T> { T get(); }
                    interface Names { <T> Entry<T> register(String id, Supplier<T> supply); }
                    interface Registries { Names create(Registry r, String ns); }
                    static Registries registries = null;
                    static final Names BLOCKS = registries.create(BuiltInRegistries.BLOCK, "trial");
                    static final Names TYPES = registries.create(BuiltInRegistries.BLOCK_ENTITY_TYPE, "trial");
                    static Entry<Block> block(String path) { return BLOCKS.register(path, Block::new); }
                    static final Entry<Block> RIGHT = block("second");
                    static final Entry<Block> LEFT = block("first");
                    static final Entry<Block> OTHER = block("asset_not_bundled");
                    static Block[] untestedBlocks() { throw new AssertionError(); }
                    static final Entry<BlockEntityType> PAIR = TYPES.register("pair", () ->
                        BlockEntityType.Builder.of(Service.FACTORY.create(), LEFT.get(), RIGHT.get()).build(null));
                    static final Entry<BlockEntityType> DYNAMIC = TYPES.register("dynamic", () ->
                        BlockEntityType.Builder.of(Service.FACTORY.create(), untestedBlocks()).build(null));
                    static final Entry<BlockEntityType> COMPUTED = TYPES.register("computed", () ->
                        BlockEntityType.Builder.of(Service.FACTORY.computed(), RIGHT.get()).build(null));
                    static final Entry<BlockEntityType> UNPROVED = TYPES.register("different_holder", () ->
                        BlockEntityType.Builder.of(Service.FACTORY.create(), OTHER.get()).build(null));
                }""",
            "trial/Factory": """
                import net.minecraft.world.level.block.entity.BlockEntityType.BlockEntitySupplier;
                public interface Factory { BlockEntitySupplier create(); BlockEntitySupplier computed(); }
                """,
            "trial/Service": """
                import java.util.ServiceLoader;
                public class Service {
                    public static final Factory FACTORY = (Factory) load(Factory.class);
                    static Object load(Class<?> service) { return ServiceLoader.load(service).findFirst().orElseThrow(); }
                }""",
            "trial/Provider": """
                import net.minecraft.core.BlockPos;
                import net.minecraft.world.level.block.entity.BlockEntity;
                import net.minecraft.world.level.block.entity.BlockEntityType.BlockEntitySupplier;
                import net.minecraft.world.level.block.state.BlockState;
                public class Provider implements Factory {
                    public static class Backing extends BlockEntity {
                        Backing(BlockPos p, BlockState s) { throw new AssertionError(); }
                    }
                    public BlockEntitySupplier create() { return Backing::new; }
                    public BlockEntitySupplier computed() { return (p,s) -> new Backing(p,s); }
                }""",
        })

    def archive(self, listed, *, missing=(), assets=("first", "second")):
        jar = self.root / "fixture.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for f in sorted(self.root.rglob("*.class")):
                name = f.relative_to(self.root).as_posix()
                if name not in missing:
                    z.write(f, name)
            for key in assets:
                z.writestr(f"assets/trial/blockstates/{key}.json", "{}")
            if listed is not None:
                z.writestr("META-INF/services/trial.Factory", listed)
        return jar

    def test_literal_blocks_exact_provider_and_constructor(self):
        self.fixture()
        q, _ = port_factories.scan(self.archive("trial.Provider # pinned declaration\n"))
        [entry] = q["block_entity_factory_links"]
        self.assertEqual(entry["id"], "trial:pair")
        self.assertEqual([r["id"] for r in entry["blocks"]], ["trial:first", "trial:second"])
        self.assertEqual(entry["constructor"]["owner"], "trial/Provider$Backing")
        self.assertEqual(entry["constructor"]["local_hierarchy"], ["trial/Provider$Backing", entities.ENTITY])
        self.assertEqual(entry["provider"], "trial/Provider")
        self.assertEqual(entry["service_declaration"]["path"], "META-INF/services/trial.Factory")
        self.assertEqual({r["path"] for r in q["factories"]}, {"pair", "dynamic", "computed", "different_holder"})
        self.assertNotIn("constructor", next(r for r in q["factories"] if r["path"] == "pair"))

    def test_ambiguous_or_unlinked_service_never_becomes_constructor_evidence(self):
        self.fixture()
        for listed, missing in (("trial.Provider\ntrial.Alternate\n", ()), (None, ()),
                                ("trial.Storage\n", ()), ("trial.Provider\n", ("trial/Provider$Backing.class",))):
            with self.subTest(listed=listed, missing=missing):
                report, _ = port_factories.scan(self.archive(listed, missing=missing))
                self.assertNotIn("block_entity_factory_links", report)
                self.assertIn("pair", {r["path"] for r in report["factories"]})
        report, _ = port_factories.scan(self.archive("trial.Provider\n", assets=("first",)))
        self.assertNotIn("block_entity_factory_links", report)


class RegistrateMachineChain(JavaFixture):
    def test_literal_holder_bindings_and_presentation_only_wrappers(self):
        registry = "com/simibubi/create/foundation/data/CreateRegistrate"
        builder = "com/simibubi/create/foundation/data/CreateBlockEntityBuilder"
        base = "com/tterrag/registrate/builders/BlockEntityBuilder"
        supplier = "com/tterrag/registrate/util/nullness/NonNullSupplier"
        block = "Lcom/tterrag/registrate/util/entry/BlockEntry;"
        entry = "Lcom/tterrag/registrate/util/entry/BlockEntityEntry;"
        factory_type = f"L{base}$BlockEntityFactory;"
        construct = f"(L{entities.TYPE};" + entities.INIT_ARGS.removeprefix("(")
        code = [
            ("STATIC",), ("GETSTATIC", "trial/Main", "REG", f"L{registry};"), ("STRING", "machine"),
            ("LAMBDA", "create", f"(){factory_type}", "CONSTRUCTOR", "trial/Machine", "<init>", construct + "V"),
            ("INVOKEVIRTUAL", registry, "blockEntity", f"(Ljava/lang/String;{factory_type})L{builder};"),
            ("LAMBDA", "get", f"()L{supplier};", "STATIC", "trial/Client", "visual", "()Ljava/lang/Object;"),
            ("INT", "0"), ("INVOKEVIRTUAL", builder, "visual", f"(L{supplier};Z)L{builder};"),
            ("INT", "2"), ("ARRAY", supplier),
            ("DUP",), ("INT", "0"), ("GETSTATIC", "trial/Blocks", "LEFT", block), ("AASTORE",),
            ("DUP",), ("INT", "1"), ("GETSTATIC", "trial/Blocks", "RIGHT", block), ("AASTORE",),
            ("INVOKEVIRTUAL", builder, "validBlocks", f"([L{supplier};)L{base};"),
            ("INVOKEVIRTUAL", base, "register", f"(){entry}"),
            ("PUTSTATIC", "trial/Types", "OTHER_NAME", entry), ("RETURN",),
        ]
        resolved = entities.registrate_machine_chain(code, "trial/Types", "OTHER_NAME")
        self.assertEqual(resolved["blocks"], [("trial/Blocks", "LEFT", block), ("trial/Blocks", "RIGHT", block)])
        self.assertEqual(resolved["factory"], code[3])
        for pos, operation in ((7, ("INVOKEVIRTUAL", builder, "mystery", code[7][3])),
                               (15, ("INT", "0")), (16, ("GETSTATIC", "trial/Blocks", "LEFT", block)),
                               (1, ("GETSTATIC", "trial/Main", "REG", "Ltrial/Other;")),
                               (19, ("INVOKEVIRTUAL", base, "get", f"(){entry}"))):
            changed = code[:pos] + [operation] + code[pos + 1:]
            self.assertIsNone(entities.registrate_machine_chain(changed, "trial/Types", "OTHER_NAME"))

    def test_first_block_after_literal_same_registry_tab_setup(self):
        import hashlib
        from port_registrate import API, REGISTRATE, BLOCK_BUILDER, BLOCK_ENTRY

        tab_type = "net/neoforged/neoforge/registries/DeferredHolder"
        tab = "L" + tab_type + ";"
        registry = f"L{REGISTRATE};"
        self.compile_fixture({
            tab_type: "public class DeferredHolder {}",
            API + "/util/nullness/NonNullFunction":
                "public interface NonNullFunction { Object apply(Object value); }",
            API + "/util/entry/BlockEntry": "public class BlockEntry {}",
            BLOCK_BUILDER: """
                import com.tterrag.registrate.util.entry.BlockEntry;
                public class BlockBuilder {
                    public BlockEntry register() { return new BlockEntry(); }
                }""",
            REGISTRATE: """
                import com.tterrag.registrate.builders.BlockBuilder;
                import com.tterrag.registrate.util.nullness.NonNullFunction;
                import net.neoforged.neoforge.registries.DeferredHolder;
                public class CreateRegistrate {
                    public static CreateRegistrate create(String name) { return new CreateRegistrate(); }
                    public CreateRegistrate setCreativeTab(DeferredHolder tab) { return this; }
                    public BlockBuilder block(String name, NonNullFunction factory) {
                        return new BlockBuilder();
                    }
                }""",
            "trial/Main": """
                import com.simibubi.create.foundation.data.CreateRegistrate;
                import net.neoforged.neoforge.registries.DeferredHolder;
                public class Main {
                    public static final CreateRegistrate REG = CreateRegistrate.create("trial");
                    public static final CreateRegistrate OTHER = CreateRegistrate.create("other");
                    public static final DeferredHolder TAB = new DeferredHolder();
                }""",
            "trial/Machine": "public class Machine { public Machine(Object props) {} }",
            "trial/Blocks": """
                import com.tterrag.registrate.util.entry.BlockEntry;
                public class Blocks {
                    static { Main.REG.setCreativeTab(Main.TAB); }
                    public static final BlockEntry MOTOR = Main.REG.block("motor", Machine::new).register();
                    public static final BlockEntry NEXT = Main.REG.block("next", Machine::new).register();
                }""",
        })
        jar = self.root / "owners.jar"
        hashes = {}
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.rglob("*.class"):
                name = path.relative_to(self.root).as_posix()
                raw = path.read_bytes()
                hashes["class", name] = hashlib.sha256(raw).hexdigest()
                archive.writestr(name, raw)
        with zipfile.ZipFile(jar) as archive:
            index = entities.ClassIndex(archive, hashes, {entities.PRIVATE_TABLES: "<type>"})
            index.tables["--tables"] = index.tables[entities.PRIVATE_TABLES]
            holder = ("trial/Blocks", "MOTOR", BLOCK_ENTRY)
            next_holder = ("trial/Blocks", "NEXT", BLOCK_ENTRY)
            self.assertEqual(entities.machine_block(index, holder, "trial"), "motor")
            self.assertEqual(entities.machine_block(index, next_holder, "trial"), "next")
            self.assertIsNone(entities.machine_block(index, holder, "other"))
            methods = index.tables["--tables"]
            key = holder[0], "<clinit>", "()V"
            actual = methods[key]
            setup = [
                ("GETSTATIC", "trial/Main", "REG", registry),
                ("GETSTATIC", "trial/Main", "TAB", tab),
                ("INVOKEVIRTUAL", REGISTRATE, "setCreativeTab", f"({tab}){registry}"),
                ("POP",),
            ]
            self.assertEqual(actual[1:5], setup)
            self.assertEqual(actual[5], setup[0])
            bad = [
                [("GETSTATIC", "trial/Main", "OTHER", registry), *actual[2:]],
                [actual[1], ("GETSTATIC", "trial/Foreign", "TAB", tab), *actual[3:]],
                [actual[1], (*actual[2][:3], "Ljava/lang/Object;"), *actual[3:]],
                [actual[1], actual[2], (*actual[3][:2], "unknown", actual[3][3]), *actual[4:]],
                [actual[1], actual[2], actual[3], *actual[5:]],
                [*setup, *setup, *actual[5:]],
                [*setup, ("GETSTATIC", "trial/Main", "OTHER", registry), *actual[6:]],
            ]
            for changed in bad:
                with self.subTest(changed=changed[:9]):
                    methods[key] = [actual[0], *changed]
                    self.assertIsNone(entities.machine_block(index, holder, "trial"))
            methods[key] = actual
            self.assertEqual(entities.machine_block(index, holder, "trial"), "motor")

    def test_static_factory_must_construct_and_return_its_exact_local_type(self):
        args = entities.REG_ARGS
        direct = ("trial/Control", "<init>", args + "V")
        key = ("trial/Control", "create", args + "Ltrial/Control;")
        make = ("LAMBDA", "create", "()" + entities.REG_FACTORY, "STATIC", *key)
        body = [("STATIC",), ("NEW", "trial/Control"), ("DUP",), ("LOAD", "0"), ("LOAD", "1"),
                ("LOAD", "2"), ("INVOKESPECIAL", *direct), ("ARETURN",)]

        class Index:
            tables = {"--tables": {key: body, direct: [("INSTANCE",), ("RETURN",)]}}

            def add(self, _):
                pass

        index = Index()
        self.assertEqual(entities.machine_target(index, make), "trial/Control")
        methods = index.tables["--tables"]
        methods[key] = body[:3] + [("GOTO", "5")] + body[4:]
        self.assertIsNone(entities.machine_target(index, make))


class RegistrateCapabilitySites(JavaFixture):
    def test_direct_neoforge_capability_binds_type_kind_and_actual_provider(self):
        cap = "net/neoforged/neoforge/capabilities"
        event = cap + "/RegisterCapabilitiesEvent"
        btype = f"L{entities.TYPE};"
        callback = ("LAMBDA", "getCapability", f"()L{cap}/ICapabilityProvider;", "STATIC",
                    "trial/Machine", "get", "(Ltrial/Machine;Lnet/minecraft/core/Direction;)Lnet/neoforged/neoforge/items/IItemHandler;")
        holder = ("trial/Types", "MACHINE", entities.REG_ENTRY)
        code = [
            ("STATIC",), ("LOAD", "0"),
            ("GETSTATIC", cap + "/Capabilities$ItemHandler", "BLOCK", f"L{cap}/BlockCapability;"),
            ("GETSTATIC", *holder),
            ("INVOKEVIRTUAL", entities.REG_ENTRY[1:-1], "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", entities.TYPE), callback,
            ("INVOKEVIRTUAL", event, "registerBlockEntity",
             f"(L{cap}/BlockCapability;{btype}L{cap}/ICapabilityProvider;)V"),
            ("RETURN",),
        ]
        hits = entities.direct_capability_sites(code)
        self.assertEqual(hits, [(holder, "item", callback[4:])])
        self.assertFalse(entities.direct_capability_sites(code[:1] + [("LOAD", "1")] + code[2:]))
        self.assertFalse(entities.direct_capability_sites(code[:5] + [("CHECKCAST", "trial/Other")] + code[6:]))
        self.assertFalse(entities.direct_capability_sites(code[:6] + [(*callback[:2], "(Ltrial/Other;)" + callback[2][2:], *callback[3:])] + code[7:]))
        self.assertFalse(entities.direct_capability_sites(code[:4] + [("IFNULL", "6")] + code[5:]))

    def test_modern_resource_and_instance_provider_belong_to_the_typed_holder(self):
        cap = entities.CAP_PACKAGE
        holder = ("trial/Types", "ACTUAL", entities.SUPPLIER)
        take = ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;")
        callback = ("LAMBDA", "getCapability", "()" + entities.CAP_PROVIDER, "VIRTUAL",
                    "trial/Device", "fluids", "(Lnet/minecraft/core/Direction;)Lnet/neoforged/neoforge/transfer/ResourceHandler;")
        group = [("LOAD", "0"), ("GETSTATIC", cap + "/Capabilities$Fluid", "BLOCK", entities.CAP_TYPE),
                 ("GETSTATIC", *holder), take, ("CHECKCAST", entities.TYPE), callback, entities.CAP_PUT]
        private = [*group]
        private[1] = ("GETSTATIC", "trial/Caps", "INTERNAL", entities.CAP_TYPE)
        self.assertEqual(entities.direct_capability_sites([("STATIC",), *private, *group, ("RETURN",)]),
                         [(holder, "fluid", callback[4:])])
        bad_retrieval = [*group]
        bad_retrieval[3] = ("INVOKEVIRTUAL", *take[1:])
        self.assertFalse(entities.direct_capability_sites([("STATIC",), *bad_retrieval, ("RETURN",)]))
        self.assertFalse(entities.direct_capability_sites([("STATIC",), *group, *group, ("RETURN",)]))

    def test_modern_static_add_listener_without_class_literal_matches_bus_parameter(self):
        entry = ("trial/Events", "add", entities.CAP_EVENT_DESC)
        bus = ("INVOKEINTERFACE", "net/neoforged/bus/api/IEventBus", "addListener",
               "(Ljava/util/function/Consumer;)V")
        load = ("LOAD", "0")
        body = [("STATIC",), load, ("LAMBDA", "accept", "()Ljava/util/function/Consumer;", "STATIC", *entry),
                bus, ("RETURN",)]
        self.assertEqual(entities.listener_registration("trial/Bootstrap", body, entry), bus)
        other = body[:1] + [("LOAD", "1")] + body[2:]
        self.assertIsNone(entities.listener_registration("trial/Bootstrap", other, entry))
        self.assertIsNone(entities.listener_registration("trial/Bootstrap", body[:1] + [("STORE", "0")] + body[1:], entry))

    def test_mod_bus_helper_keeps_injected_bus_and_exact_allocated_receiver(self):
        caller = ("trial/Owner", "<init>", entities.BUS_ARG)
        forwarder = ("trial/Wiring", "setup", entities.BUS_ARG)
        field = ("trial/Owner", "wiring", "Ltrial/Wiring;")
        body = [("INSTANCE",), ("LOAD", "0"), ("NEW", "trial/Wiring"), ("DUP",),
                ("INVOKESPECIAL", "trial/Wiring", "<init>", "()V"), ("PUTFIELD", *field),
                ("LOAD", "0"), ("GETFIELD", *field), ("LOAD", "1"),
                ("INVOKEVIRTUAL", *forwarder), ("RETURN",)]
        tables = {forwarder: [("INSTANCE",), ("RETURN",)],
                  ("trial/Owner", "<fields>", "-"): [("INSTANCE", *field[1:])]}
        self.assertTrue(entities.bus_forwarder(body, caller, forwarder, tables))
        self.assertFalse(entities.bus_forwarder(body[:2] + [("NEW", "trial/Proxy")] + body[3:], caller, forwarder, tables))
        self.assertFalse(entities.bus_forwarder(body[:8] + [("LOAD", "2")] + body[9:], caller, forwarder, tables))
        self.assertFalse(entities.bus_forwarder(body[:6] + [("IFNE", "10")] + body[6:], caller, forwarder, tables))

    def test_grouped_policy_expands_shared_ports_but_refuses_duplicate_claims(self):
        site = ["trial/Events", "attach"]
        group = {"groups": ["A", "B"], "site": site, "kinds": ["item"]}
        saw = entities.capability_policy([group], ["A", "B"])
        self.assertEqual(list(saw), ["A", "B"])
        self.assertEqual(saw["A"], {"site": site, "entry": site, "kinds": ["item"]})
        with self.assertRaises(ValueError):
            entities.capability_policy([group, {**group, "groups": ["A"]}], ["A", "B"])

    def test_archive_local_helper_preserves_the_event_and_owner_reference(self):
        cap = entities.CAP_PACKAGE
        owner = "trial/Register"
        field = ("trial/Types", "FIRST", entities.REG_ENTRY)
        second = (field[0], "SECOND", field[2])
        method = (owner, "registerEnergy", entities.CAP_HELPER_DESC)
        provider = ("LAMBDA", "getCapability", "()" + entities.CAP_PROVIDER, "STATIC",
                    owner, "provider", f"(L{entities.ENTITY};{entities.DIRECTION})Lnet/neoforged/neoforge/energy/IEnergyStorage;")
        helper = [("INSTANCE",), ("LOAD", "1"),
                  ("GETSTATIC", cap + "/Capabilities$EnergyStorage", "BLOCK", entities.CAP_TYPE),
                  ("LOAD", "2"), provider, entities.CAP_PUT, ("RETURN",)]
        call = ("INVOKEVIRTUAL", *method)

        def invoke(holder):
            return [("LOAD", "0"), ("LOAD", "1"), ("GETSTATIC", *holder), entities.ENTRY_GET,
                    ("CHECKCAST", entities.TYPE), call]

        body = [("INSTANCE",), *invoke(field), *invoke(second), ("RETURN",)]
        private = (owner, "<private>", method[1] + method[2])
        methods = {method: helper, private: []}
        self.assertEqual(entities.propagated_capability_sites(body, owner, methods),
                         [(field, "energy", provider[4:]), (second, "energy", provider[4:])])
        self.assertFalse(entities.propagated_capability_sites(body, owner, {method: helper}))
        self.assertFalse(entities.propagated_capability_sites(body[:3] + [("IFNULL", "9")] + body[4:], owner, methods))
        self.assertFalse(entities.propagated_capability_sites(body[:-1] + [("IFNULL", "20"), call, ("RETURN",)], owner, methods))
        self.assertFalse(entities.propagated_capability_sites(body, owner, {method: helper[:3] + [("LOAD", "1")] + helper[4:], private: []}))


    def test_typed_hook_must_be_unconditional_and_on_the_injected_bus(self):
        owner = "trial/Main"
        entry = ("trial/Listener", "attach", entities.CAP_EVENT_DESC)
        call = ("INVOKEINTERFACE", "net/neoforged/bus/api/IEventBus", "addListener",
                "(Ljava/lang/Class;Ljava/util/function/Consumer;)V")
        event = f"L{entities.CAP_EVENT};"
        dynamic = ("LAMBDA", "accept", "()Ljava/util/function/Consumer;", "STATIC", *entry)
        sites = [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
                 ("LOAD", "1"), ("CLASS", event), dynamic, call, ("RETURN",)]
        self.assertEqual(entities.listener_registration(owner, sites, entry), call)
        for swapped in [("LOAD", "2"), ("STORE", "1"), ("IFNULL", "9"), ("GOTO", "9")]:
            stale = sites[:3] + [swapped] + sites[4:] if swapped == ("LOAD", "2") else sites[:3] + [swapped] + sites[3:]
            self.assertIsNone(entities.listener_registration(owner, stale, entry))
        self.assertIsNone(entities.listener_registration(owner, sites[:-1] + sites[3:], entry))
        bound = (owner, "run", entities.CAP_EVENT_DESC)
        bound_call = (*call[:3], "(Ljava/util/function/Consumer;)V")
        body = sites[:4] + [("LOAD", "0"),
                           ("LAMBDA", "accept", f"(L{owner};)Ljava/util/function/Consumer;", "VIRTUAL", *bound),
                           bound_call, ("RETURN",)]
        self.assertEqual(entities.listener_registration(owner, body, bound), bound_call)
        self.assertIsNone(entities.listener_registration("trial/Other", body, bound))

    def test_only_one_direct_event_forward_to_same_static_method(self):
        site = ("trial/Machine", "attach", entities.CAP_EVENT_DESC)
        call = ("INVOKESTATIC", *site)
        code = [("STATIC",), ("LOAD", "0"), call, ("RETURN",)]
        self.assertTrue(entities.forwards_capability_event(code, site))
        self.assertTrue(entities.forwards_capability_event(code[:-1] + [("IFNULL", "6"), ("RETURN",)], site))
        self.assertFalse(entities.forwards_capability_event(code[:1] + [("ACONST_NULL",)] + code[2:], site))
        self.assertFalse(entities.forwards_capability_event(code[:-1] + code[1:], site))
        self.assertFalse(entities.forwards_capability_event(code[:1] + [("GOTO", "9")] + code[1:], site))

    def test_client_only_mod_entry_and_subscription_are_not_server_owners(self):
        mod, sub = entities.NEO_MOD, entities.NEO_SUBSCRIBER
        self.assertTrue(entities.server_event("trial/Common", [{"@": mod, "value": "trial"}]))
        self.assertFalse(entities.server_event("trial/Client", [{"@": mod, "value": "trial", "dist": ["CLIENT"]}]))
        self.assertFalse(entities.server_event("trial/Client", [{"@": sub, "value": ["CLIENT"]}]))
        self.assertFalse(entities.server_event("net/minecraft/client/ClientMain", []))


class FabricMachineOwners(JavaFixture):
    def test_builder_keeps_both_physical_block_getters_and_the_original_constructor(self):
        make = "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder"
        creator = f"L{make}$Factory;"
        factory = ("LAMBDA", "create", "()" + creator, "CONSTRUCTOR", "trial/Chest", "<init>",
                   entities.INIT_ARGS + "V")
        build = ("INVOKEVIRTUAL", make, "build", f"()L{entities.TYPE};")
        into = ("INVOKESTATIC", make, "create", f"({creator}[L{entities.BLOCK};)L{make};")
        left = ("trial/Registry", "leftChest", f"()L{entities.BLOCK};")
        right = ("trial/Registry", "oxidizedChest", f"()L{entities.BLOCK};")
        pattern = [factory, ("INT", "2"), ("ARRAY", entities.BLOCK),
                   ("DUP",), ("INT", "0"), ("INVOKESTATIC", *left), ("AASTORE",),
                   ("DUP",), ("INT", "1"), ("INVOKESTATIC", *right), ("AASTORE",), into, build]
        self.assertEqual(entities.fabric_builder(pattern), ("trial/Chest", [left, right]))
        self.assertIsNone(entities.fabric_builder(pattern[:8] + [("INT", "0")] + pattern[9:]))
        self.assertIsNone(entities.fabric_builder(pattern[:9] + [("INVOKESTATIC", *left)] + pattern[10:]))
        self.assertIsNone(entities.fabric_builder(pattern[:-1] + [(*build[:2], "create", build[3])]))

    def test_resolved_registration_accepts_prior_closed_loop_but_not_a_bypass(self):
        prefix = [("INSTANCE",), ("LOAD", "2"), ("IF_ICMPGE", "4"), ("GOTO", "0"), ("LOAD", "3")]
        body = prefix + [("GETSTATIC", "trial/Types", "INSTANCE", "Ltrial/Types;"), ("RETURN",)]
        self.assertTrue(entities.registration_reached(body, 5, "1"))
        self.assertFalse(entities.registration_reached(body[:2] + [("IF_ICMPGE", "5")] + body[3:], 5, "1"))
        self.assertFalse(entities.registration_reached(body[:4] + [("STORE", "1")] + body[5:], 5, "1"))


class DeferredMachineOwners(JavaFixture):
    def test_reads_legacy_builder_and_modern_constructor_with_the_same_actual_array(self):
        entity = entities.TYPE
        block = entities.BLOCK
        supplier = entities.MAKE
        forge = 'Lnet/minecraftforge/registries/RegistryObject;'
        neo = 'Lnet/neoforged/neoforge/registries/DeferredBlock;'

        def slots(holder):
            return [
                ('INT', '1'), ('ARRAY', block), ('DUP',), ('INT', '0'),
                ('GETSTATIC', 'trial/Blocks', 'ACTUAL', holder),
                ('INVOKEVIRTUAL', holder[1:-1], 'get', '()Ljava/lang/Object;'),
                ('CHECKCAST', block), ('AASTORE',),
            ]

        def supplier_ref(method):
            return ('LAMBDA', method, f'()L{supplier};', 'CONSTRUCTOR',
                    'trial/Machine', '<init>', entities.INIT_ARGS + 'V')

        args = f'(L{supplier};[L{block};)'
        modern = [('STATIC',), ('NEW', entity), ('DUP',), supplier_ref('create'), *slots(neo),
                  ('INVOKESPECIAL', entity, '<init>', args + 'V'), ('ARETURN',)]
        legacy = [('STATIC',), supplier_ref('m_155267_'), *slots(forge),
                  ('INVOKESTATIC', entity + '$Builder', 'm_155273_', args + f'L{entity}$Builder;'),
                  ('ACONST_NULL',),
                  ('INVOKEVIRTUAL', entity + '$Builder', 'm_58966_', f'(Lcom/mojang/datafixers/types/Type;)L{entity};'),
                  ('ARETURN',)]
        for code, holder in [(modern, neo), (legacy, forge)]:
            self.assertEqual(entities.deferred_machine_builder(code),
                             ('trial/Machine', [('trial/Blocks', 'ACTUAL', holder)]))
            cast = code.index(('CHECKCAST', block))
            self.assertIsNone(entities.deferred_machine_builder(code[:cast] +
                             [('CHECKCAST', 'trial/Other')] + code[cast + 1:]))
        self.assertIsNone(entities.deferred_machine_builder(modern[:7] + [('INT', '1')] + modern[8:]))
        self.assertIsNone(entities.deferred_machine_builder(modern[:1] + [('GOTO', '9')] + modern[1:]))

    def test_registry_kind_and_literal_namespace_are_both_required(self):
        forge = 'net/minecraftforge/registries/DeferredRegister'
        old_type = 'Lnet/minecraftforge/registries/IForgeRegistry;'
        legacy = [('GETSTATIC', 'net/minecraftforge/registries/ForgeRegistries', 'BLOCK_ENTITY_TYPES', old_type),
                  ('STRING', 'trial'), ('INVOKESTATIC', forge, 'create', f'({old_type}Ljava/lang/String;)L{forge};')]
        self.assertEqual(entities.deferred_kind_namespace(legacy, f'L{forge};', 'entity'), 'trial')
        self.assertIsNone(entities.deferred_kind_namespace(legacy, f'L{forge};', 'block'))
        self.assertIsNone(entities.deferred_kind_namespace(
            legacy[:1] + [('LOAD', '0')] + legacy[2:], f'L{forge};', 'entity'))

    def test_deferred_block_with_properties_supplier_checks_the_original_block(self):
        from unittest.mock import patch

        holder = ('trial/Blocks', 'ACTUAL', entities.NEO_HOLDER)
        registry = ('trial/Blocks', 'BLOCKS', f'L{entities.NEO_DEFERRED}$Blocks;')
        props = 'Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;'
        block = [
            ('GETSTATIC', *registry), ('STRING', 'actual'),
            ('LAMBDA', 'apply', '()' + entities.FUNCTION, 'CONSTRUCTOR', 'trial/Block', '<init>', f'({props})V'),
            ('LAMBDA', 'get', '()' + entities.SUPPLIER, 'STATIC', props[1:-1], 'of', '()' + props),
            ('INVOKEVIRTUAL', registry[2][1:-1], 'registerBlock',
             f'({entities.STRING}{entities.FUNCTION}{entities.SUPPLIER}){entities.NEO_BLOCK_HOLDER}'),
        ]
        root = [('STRING', 'trial'), ('INVOKESTATIC', entities.NEO_DEFERRED, 'createBlocks',
                                     f'({entities.STRING}){registry[2]}')]
        with patch.object(entities, 'deferred_fragment', side_effect=lambda _, field: block if field == holder else root):
            self.assertEqual(entities.deferred_block(None, 'trial', holder), 'actual')
            self.assertIsNone(entities.deferred_block(None, 'other', holder))
            block[3] = ('LOAD', '2')
            self.assertIsNone(entities.deferred_block(None, 'trial', holder))
