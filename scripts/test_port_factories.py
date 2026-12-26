"""Discover literal factories without executing any initializer or supplier."""

import json
import zipfile
from unittest.mock import patch

import port_actions
import port_factories
import port_hooks
import port_items
import port_modules
import port_plan
from port_test_fixture import JavaFixture


class Factories(JavaFixture):
    def test_opaque_fluent_calls_are_evidence_not_component_or_registry_bindings(self):
        self.compile_fixture({"demo/Widget": """
            import java.util.function.Supplier;
            public class Widget {
                interface RegistryWrapper {
                    Supplier<Widget> register(String key, Supplier<Widget> factory);
                }
                static class Params {
                    Params a(int n) { throw new AssertionError(); }
                    Params b(int n) { throw new AssertionError(); }
                }
                Widget(int index, Params p) { throw new AssertionError(); }
                static final RegistryWrapper REG = null;
                static int unknown;
                static {
                    REG.register("pair", () -> new Widget(7, new Params().a(1).b(0)));
                    REG.register("dynamic", () -> new Widget(7, new Params().a(unknown)));
                    REG.register("duplicate", () -> new Widget(7, new Params().a(1).a(2)));
                    REG.register("opaque_prefix", () -> new Widget(unknown, new Params().a(1)));
                }
                static void notRegistration() {
                    REG.register("outside", () -> new Widget(7, new Params().a(1)));
                }
            }
        """})
        jar = self.root / "opaque.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.rglob("*.class"):
                archive.write(path, path.relative_to(self.root))
        report, _ = port_factories.scan(jar)
        rows = {row["path"]: row for row in report["factories"]}
        owner = "demo/Widget$Params"
        pair = rows["pair"]
        self.assertEqual(pair["builder_operand"], dict(index=1, descriptor=f"L{owner};", new=owner, calls=[
            dict(owner=owner, method=name, descriptor=f"(I)L{owner};",
                 argument=dict(descriptor="I", literal=n)) for name, n in [("a", "1"), ("b", "0")]]))
        self.assertNotIn("arguments", pair)
        self.assertFalse(port_factories.reviewed(pair, "demo.Widget", "register", "demo"))
        for key in ("dynamic", "duplicate", "opaque_prefix", "outside"):
            self.assertNotIn("builder_operand", rows[key])

    def test_opaque_fluent_operand_refuses_aliases_unknowns_and_mixed_descriptors(self):
        owner = "example/Params"
        decl = f"(L{owner};)V"
        prefix = port_factories.constructor(owner)
        arg = ("INT", "7")

        def setter(name):
            return ("INVOKEVIRTUAL", owner, name, f"(I)L{owner};")

        parse = port_factories.builder_operand
        full = [arg, setter("a"), arg, setter("b"), arg, setter("c")]
        self.assertEqual(len(parse(prefix + full, decl)["calls"]), 3)
        for tail in ([arg, ("INVOKEVIRTUAL", owner, "a", "(I)Ljava/lang/Object;")],
                     [arg, ("INVOKEVIRTUAL", "other/P", "a", "(I)Lother/P;")],
                     [arg, ("INVOKEVIRTUAL", owner, "a", f"(Z)L{owner};")],
                     [arg, ("INVOKEINTERFACE", owner, "a", f"(I)L{owner};")],
                     [arg, setter("?")], [arg, setter("<init>")], [arg, ("INVOKEVIRTUAL",)],
                     [("INT", 7), setter("a")], [arg, setter(None)],
                     [("INT", "2147483648"), setter("a")], [("INT", "3.5"), setter("a")],
                     [("LOAD", "0"), setter("a")], [("?",), setter("a")],
                     [arg, setter("a"), arg, setter("a")], full + [arg, setter("d")]):
            with self.subTest(tail=tail):
                self.assertIsNone(parse(prefix + tail, decl))
        self.assertIsNone(parse([("GETSTATIC", "example/T", "P", f"L{owner};"), arg, setter("a")], decl))
        self.assertIsNone(parse(prefix + [arg, setter("a")], f"(IL{owner};)V"))
        self.assertIsNone(parse(prefix + [arg, setter("a")], f"(L{owner};I)V"))
        dynamic = [("GETSTATIC", "example/T", "P", f"L{owner};")]
        for head in (prefix, dynamic):
            self.assertIsNone(parse(head + prefix + full, f"(L{owner};L{owner};)V"))
        self.assertEqual(parse([arg] + prefix + full, f"(IL{owner};)V")["index"], 1)

    def test_custom_item_supplier_keeps_checked_properties_as_evidence_only(self):
        self.compile_fixture({
            port_items.RARITY: "public enum Rarity { EPIC }",
            port_items.ITEM: """
                public class Item {
                    public static class Properties {
                        public Properties stacksTo(int n) { throw new AssertionError(); }
                        public Properties rarity(Rarity r) { throw new AssertionError(); }
                        public Properties fireResistant() { throw new AssertionError(); }
                    }
                }
            """,
            "demo/Custom": """
                import net.minecraft.world.item.*;
                import java.util.function.Supplier;
                public class Custom {
                    static int count;
                    Custom(int n, Item.Properties p) { throw new AssertionError(); }
                    static void define(String id, Supplier<Custom> factory) { throw new AssertionError(); }
                    static {
                        define("all", () -> new Custom(1, new Item.Properties().rarity(Rarity.EPIC)
                            .fireResistant().stacksTo(16)));
                        define("dynamic", () -> new Custom(1, new Item.Properties().stacksTo(count)));
                        define("duplicate", () -> new Custom(1, new Item.Properties().stacksTo(2).stacksTo(3)));
                    }
                }
            """})
        jar = self.root / "custom.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.rglob("*.class"):
                archive.write(path, path.relative_to(self.root))
        report, _ = port_factories.scan(jar)
        rows = {row["path"]: row for row in report["factories"]}
        self.assertIn("arguments", rows["all"])
        self.assertEqual(rows["all"]["arguments"], [
            dict(descriptor="I", literal="1"),
            dict(descriptor=f"L{port_items.PROPS};", new=port_items.PROPS, components={
                "minecraft:rarity": "epic", "minecraft:max_stack_size": 16,
                "minecraft:damage_resistant": {"types": "#minecraft:is_fire"}})])
        self.assertFalse(port_factories.reviewed(rows["all"], "demo.Custom", "define", "demo"))
        for name in ("dynamic", "duplicate"):
            self.assertEqual(rows[name]["shape"], "supplier")
            self.assertNotIn("arguments", rows[name])

    def test_property_chain_requires_a_fresh_final_builder_and_exact_setters(self):
        props = port_items.PROPS
        prefix = port_factories.constructor(props)
        desc = f"(L{props};)V"
        setter = ("INVOKEVIRTUAL", props, "m_41487_", f"(I)L{props};")
        stack = ("INT", "64")
        parse = port_factories.constructor_arguments
        args = parse([*prefix, stack, setter], desc)
        self.assertIsNotNone(args)
        self.assertEqual(args[0]["components"], {"minecraft:max_stack_size": 64})
        nullable = [("ACONST_NULL",), *prefix, stack, setter]
        self.assertEqual(parse(nullable, f"(Ldemo/Key;L{props};)V"),
                         [dict(descriptor="Ldemo/Key;", literal=None), *args])
        self.assertIsNone(parse(nullable, f"(IL{props};)V"))
        for tail in (
                [("INT", "0"), setter], [("INT", "100"), setter], [("LOAD", "0"), setter],
                [stack, ("INVOKEVIRTUAL", "demo/Other", *setter[2:])],
                [stack, (*setter[:3], "(I)V")], [stack, setter, ("INT", "1")],
                [stack, setter, ("INVOKEVIRTUAL", props, "custom", f"()L{props};")],
                [("GETSTATIC", "demo/Other", "EPIC", f"L{port_items.RARITY};"),
                 ("INVOKEVIRTUAL", props, "rarity", f"(L{port_items.RARITY};)L{props};")]):
            with self.subTest(tail=tail):
                self.assertIsNone(parse(prefix + tail, desc))
        self.assertIsNone(parse([*prefix, stack, setter, stack], f"(L{props};I)V"))
        self.assertIsNone(parse([("GETSTATIC", "demo/C", "P", f"L{props};"), stack, setter], desc))

    def test_supplier_arguments_are_complete_symbolic_evidence_not_bindings(self):
        self.compile_fixture({"demo/Makers": """
            import java.util.function.Supplier;
            public class Makers {
                static class Kind {}
                static class Options {}
                static class Thing {
                    Thing(Kind kind, int level, boolean flag, Options props) { throw new AssertionError(); }
                }
                static final Supplier<Kind> kind = () -> { throw new AssertionError(); };
                static Kind field;
                static int variable;
                static int helper() { return 42; }
                static void define(String name, Supplier<Thing> f) { throw new AssertionError(); }
                static {
                    define("egg", () -> new Thing(kind.get(), -8, true, new Options()));
                    define("variant", () -> new Thing(field, 1, false, new Options()));
                    define("computed", () -> new Thing(field, helper(), false, new Options()));
                    define("mutable", () -> new Thing(field, variable, false, new Options()));
                    define("choice", () -> new Thing(variable > 0 ? field : kind.get(), 0, true, new Options()));
                }
            }
        """})
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.rglob("*.class"):
                archive.write(path, path.relative_to(self.root))
        report, _ = port_factories.scan(jar)
        rows = {row["path"]: row for row in report["factories"]}
        self.assertEqual(rows["egg"]["arguments"], [
            dict(descriptor="Ldemo/Makers$Kind;", supplier=("demo/Makers", "kind", port_factories.SUPPLIER)),
            dict(descriptor="I", literal="-8"), dict(descriptor="Z", literal="1"),
            dict(descriptor="Ldemo/Makers$Options;", new="demo/Makers$Options")])
        self.assertEqual(rows["variant"]["arguments"][0]["field"], ("demo/Makers", "field", "Ldemo/Makers$Kind;"))
        for name in ("computed", "mutable", "choice"):
            self.assertNotIn("arguments", rows[name])
        self.assertNotIn("shape", rows["choice"])
        self.assertFalse(port_factories.reviewed(rows["egg"], "demo.Makers$Thing", "define", "demo"))

    def test_constructor_arguments_reject_partial_mistyped_or_opaque_operands(self):
        holder = "net/neoforged/neoforge/registries/DeferredBlock"
        field = ("GETSTATIC", "demo/Types", "PLANT", f"L{holder};")
        call = ("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;")
        cast = ("CHECKCAST", "demo/Block")
        code = [field, call, cast, ("DOUBLE", "1.5"), ("INT", "0")]
        signature = "(Ldemo/Block;DZ)V"
        self.assertEqual(port_factories.constructor_arguments(code, signature)[0]["supplier"], field[1:])
        for bad in (code[:-1], code + [("INT", "1")], code[:-1] + [("INT", "2")],
                    [field, call, ("CHECKCAST", "demo/Other"), *code[3:]],
                    [field, ("INVOKEVIRTUAL", "demo/Other", *call[2:]), *code[2:]],
                    [("GETSTATIC", "?", *field[2:]), *code[1:]]):
            self.assertIsNone(port_factories.constructor_arguments(bad, signature))
        for desc in ("(Ldemo/Block;FZ)V", "([Ldemo/Block;DZ)V", "(Ldemo/Block;DZ)I", "(Ldemo//Block;DZ)V", "()V"):
            self.assertIsNone(port_factories.constructor_arguments(code, desc))

    def test_property_factory_keeps_field_reads_without_approving_a_constructor(self):
        self.compile_fixture({"demo/Upgrades": """
            import java.util.function.Function;
            public class Upgrades {
                static class Settings { int slots; }
                static final Settings config = new Settings();
                static class Properties {}
                static class Filter { Filter(int n, Properties p) {} }
                static void add(String id, Function<Properties, Filter> make) { throw new AssertionError(); }
                static {
                    add("normal", p -> new Filter(config.slots, p));
                    add("guard", p -> new Filter(config.slots > 0 ? 3 : 0, p));
                    add("ignored", p -> new Filter(2, new Properties()));
                }
            }
        """})
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for path in self.root.rglob("*.class"):
                z.write(path, path.relative_to(self.root))
        report, _ = port_factories.scan(jar)
        rows = {row["path"]: row for row in report["factories"]}
        row = rows["normal"]
        self.assertEqual(row["shape"], "function")
        self.assertEqual(row["parameter"], "demo/Upgrades$Properties")
        self.assertEqual(row["constructor"], "demo/Upgrades$Filter")
        self.assertEqual(row["descriptor"], "(ILdemo/Upgrades$Properties;)V")
        self.assertIn(("demo/Upgrades$Settings", "slots", "I"), row["reads"])
        self.assertIn("review", row)
        self.assertTrue(row["factory_source"] and row["source"] != row["factory_source"])
        self.assertNotIn("constructor", rows["guard"])
        self.assertNotIn("constructor", rows["ignored"])

    def test_deferred_bindings_check_loader_registry_and_reviewed_body(self):
        def entry(method, owner, path, target):
            return dict(caller=(owner, "<clinit>", "()V"), path=path, opcode="INVOKEVIRTUAL",
                        register=port_factories.deferred(method), namespace="demo", source="class hash",
                        factory=(target, "<init>", f"(L{port_factories.PROPERTY_TYPES[method]};)V"),
                        constructor=target, shape="reference")

        item = entry("registerItem", "demo/Items", "kit", "demo/Kit")
        block = entry("registerBlock", "demo/Blocks", "mat", "demo/Mat")
        block.update(shape="function", parameter=port_factories.PROPERTY_TYPES["registerBlock"],
                     code_sha256="a" * 64, review="review properties and constructor arguments",
                     factory=("demo/Blocks", "lambda$0", "(LProps;)Ldemo/Mat;"))
        labels = {"demo": {"item.demo.kit": "Kit", "block.demo.mat": "Mat"}}
        block_rule = dict(owner="demo.Blocks", method="registerBlock", labels="block.demo",
                          bindings={"mat": dict(constructor="demo.Mat", code_sha256="a" * 64)})
        rule = dict(owner="demo.Items", method="registerItem", namespace="demo", labels="item.demo",
                    bindings={"kit": "demo.Kit"}, groups={"block": block_rule})

        def bind(*rows):
            with patch.object(port_factories, "scan", return_value=({"factories": rows}, labels)):
                return port_factories.resolve(None, rule, digest=None)[0]

        self.assertEqual(bind(item, block), {"kit": ("demo:kit", "Kit"), "block_mat": ("demo:mat", "Mat")})
        for change in (dict(namespace="foreign"), dict(factory=("demo/Kit", "<init>", "()V")),
                       dict(caller=("other/Items", "<clinit>", "()V")), dict(opcode="INVOKESTATIC")):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "constructor for kit"):
                bind(dict(item, **change), block)
        for change in (dict(parameter="other/Properties"), dict(code_sha256="b" * 64),
                       dict(review="outside an unconditional class initializer")):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "constructor for mat"):
                bind(item, dict(block, **change))
        with self.assertRaisesRegex(ValueError, "ambiguous factory"):
            bind(item, block, block)
        with self.assertRaisesRegex(ValueError, "indirect factory"):
            port_factories.resolve_group({"factories": [block]}, labels, "demo/Blocks", "demo",
                                         dict(block_rule, bindings={}), ["mat"])

    def test_constructor_supplier_and_nested_builder_remain_distinct(self):
        self.compile_fixture({"demo/Bindings": """
            import java.util.function.Supplier;
            public class Bindings {
                static class Clock {}
                static Object build(Supplier<Object> f) { throw new AssertionError(); }
                static void define(String id, Supplier<Object> f) { throw new AssertionError(); }
                static {
                    define("clock", Clock::new);
                    define("manual", () -> new Clock());
                    define("nested", () -> build(Clock::new));
                    define("conditional", () -> Math.random() > .5 ? new Clock() : null);
                }
            }
        """})
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for path in self.root.rglob("*.class"):
                z.write(path, path.relative_to(self.root))
            z.writestr("assets/demo/lang/en_us.json", '{"demo.wait.clock":"Wait for clock"}')
        report, labels = port_factories.scan(jar)
        rows = {row["path"]: row for row in report["factories"]}
        self.assertEqual(rows["clock"]["shape"], "reference")
        self.assertEqual(rows["manual"]["shape"], "supplier")
        self.assertEqual(rows["nested"]["shape"], "nested")
        self.assertIn("review", rows["nested"])
        self.assertNotIn("constructor", rows["conditional"])
        self.assertEqual(rows["clock"]["constructor"], "demo/Bindings$Clock")
        port = self.root / "demo"
        rules = dict(owner="demo.Bindings", method="define", namespace="demo", labels="demo.wait",
                     bindings={"clock": "demo.Bindings$Clock"})
        policy = port / port_factories.RULES
        policy.write_text(json.dumps(rules))
        with patch.object(port_factories, "scan", return_value=(report, labels)):
            bound, other, sources = port_factories.select(jar, port)
            self.assertEqual(other, ["conditional", "manual", "nested"])
            self.assertEqual(bound["clock"], ("demo:clock", "Wait for clock"))
            output = port / port_factories.OUTPUT
            output.parent.mkdir()
            output.write_bytes(port_factories.module(bound))
            update = {"status": "changed", "changed": ["test()Z"]}
            entry = dict(jar=jar, port=port, sha256=report["sha256"], methods={sources["clock"]: update})
            row, = port_plan.generated(entry, {})
            self.assertEqual(row["changed"], {"clock": update})
            for edit in ({"review": "guarded"}, {"source": None}, {"factory": ("new/Clock", "<init>", "()V")}):
                with self.subTest(edit=edit), patch.dict(rows["clock"], edit), self.assertRaisesRegex(ValueError, "clock"):
                    port_factories.select(jar, port)
            report["factories"].append(rows["clock"])
            with self.assertRaisesRegex(ValueError, "ambiguous"):
                port_factories.select(jar, port)

    def test_bind_extends_only_an_unchanged_reviewed_module(self):
        self.compile_fixture({"demo/Registry": """
            import java.util.function.Supplier;
            public class Registry {
                static abstract class Wait { abstract boolean tick(); }
                static class Clock extends Wait { boolean tick() { return true; } }
                static class Bell extends Wait { boolean tick() { return false; } }
                static class Alarm {}
                static void act(String id, Supplier<Object> f) { throw new AssertionError(); }
                static void define(String id, Supplier<Object> f) { throw new AssertionError(); }
                static {
                    define("clock", Clock::new);
                    define("bell", Bell::new);
                    act("clock", Alarm::new);
                    define("wrapped", () -> new Clock());
                }
            }
        """})
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for path in self.root.rglob("*.class"):
                z.write(path, path.relative_to(self.root))
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            z.writestr("assets/demo/lang/en_us.json", json.dumps({
                "demo.wait.clock": "Clock", "demo.wait.bell": "Ring", "demo.action.clock": "Set clock"}))
        port = self.root / "demo"
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        policy = port / port_factories.RULES
        policy.write_text(json.dumps(dict(owner="demo.Registry", method="define", namespace="demo",
                                          labels="demo.wait", bindings={"clock": "demo.Registry$Clock"})))
        output = port / port_factories.OUTPUT
        output.parent.mkdir()
        output.write_bytes(port_factories.module({"clock": ("demo:clock", "Clock")}))
        entries = [dict(jar=str(jar), port=str(port))]
        port_modules.refresh(entries, ["factory"], explicit=True, write=True)

        def bind(*names, write=True, group=()):
            row, = port_modules.refresh(entries, explicit=True, bind_factory=names, factory_group=group, write=write)
            return row["changes"]

        before = output.read_bytes()
        self.assertEqual(len(bind("bell", write=False)), 3)
        with self.assertRaisesRegex(ValueError, "indirect factory"):
            bind("bell", "wrapped")
        self.assertEqual(output.read_bytes(), before)
        output.write_bytes(before + b"// local edit")
        with self.assertRaisesRegex(ValueError, "locally edited"):
            bind("bell")
        output.write_bytes(before)
        bind("bell")
        self.assertIn("demo:bell", output.read_text())
        self.assertEqual(json.loads(policy.read_text())["bindings"]["bell"], "demo.Registry$Bell")
        self.assertEqual(bind("bell"), [])
        self.check_sibling_binding(jar, port)
        action = ("command", "act", "demo.action")
        self.assertEqual(len(bind("clock", group=action)), 3)
        self.assertEqual(bind("clock", group=action), [])
        self.assertIn('COMMAND_CLOCK: (&str, &str) = ("demo:clock", "Set clock")', output.read_text())
        self.assertEqual(port_factories.select(jar, port)[2]["command_clock"], "demo/Registry$Alarm.class")
        before = output.read_bytes()
        with self.assertRaisesRegex(ValueError, "changed factory group"):
            bind("clock", group=("command", "act", "demo.wait"))
        with self.assertRaisesRegex(ValueError, "repeated factory group"):
            bind("clock", group=("other", "define", "demo.wait"))
        with self.assertRaisesRegex(ValueError, "missing or indirect"):
            bind("bell", group=action)
        self.assertEqual(output.read_bytes(), before)
        with zipfile.ZipFile(jar, "a") as z:
            z.writestr("new.txt", "unreviewed release")
        with self.assertRaisesRegex(ValueError, "recorded release"):
            bind("clock")

    def check_sibling_binding(self, jar, port):
        tests = self.root / "tests"
        (tests / "scenarios").mkdir(parents=True)
        for name in ("clock", "bell", "other"):
            package = "other" if name == "other" else "demo"
            (tests / f"scenarios/{name}.txt").write_text(f"mods target/mods/{package}.mmc\n")
        (self.root / "docs").mkdir()
        (self.root / "docs/MECHANICS.md").write_text("## Demo\n- [ ] Waits\n")
        (port / "src/waits.rs").touch()
        clock = dict(rust="src/waits.rs", mechanic=["Demo", "Waits"], scenarios=["clock"], review="Clock time")
        path = port / "hook-checks.json"
        path.write_text(json.dumps({"demo/Registry$Clock.tick()Z": clock}))
        before = path.read_bytes()
        catalog = {"demo/Registry$Wait.tick()Z": dict(kind="override", candidate="demo:wait", review="Wait")}
        with patch.object(port_actions, "TESTS", tests), patch.object(port_hooks, "aliases", return_value=catalog):
            args = jar, port, "bell", "clock"
            with self.assertRaisesRegex(ValueError, "loading demo"):
                port_factories.link_check(*args, ["other"], "Wrong package", write=True)
            preview = port_factories.link_check(*args, ["bell"], "Ring")
            self.assertEqual(path.read_bytes(), before)
            self.assertEqual(preview, {"demo/Registry$Bell.tick()Z": dict(clock, scenarios=["bell"], review="Ring")})
            port_factories.link_check(*args, ["bell"], "Ring", write=True)
            saved = path.read_bytes()
            with self.assertRaisesRegex(ValueError, "already reviewed"):
                port_factories.link_check(*args, ["clock"], "Replace", write=True)
            self.assertEqual(path.read_bytes(), saved)

            (tests / "scenarios/both.txt").write_text("mods target/mods/demo.mmc\n")
            with self.assertRaisesRegex(ValueError, "reviewed server override"):
                port_factories.cover_checks(jar, port, ["clock", "unknown"], ["both"], write=True)
            self.assertEqual(path.read_bytes(), saved)
            port_factories.cover_checks(jar, port, ["clock", "bell"], ["both", "both"], write=True)
            linked = json.loads(path.read_bytes())
            self.assertEqual(linked["demo/Registry$Clock.tick()Z"], dict(clock, scenarios=["clock", "both"]))
            self.assertEqual(linked["demo/Registry$Bell.tick()Z"]["scenarios"], ["bell", "both"])

    def test_conditional_registration_cannot_be_bound_as_an_unconditional_reference(self):
        ops = [("STATIC",), ("GETSTATIC", "lib/Config", "enabled", "Z"), ("IFEQ", "6"), ("STRING", "gate"),
               ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "CONSTRUCTOR", "demo/Gate", "<init>", "()V"),
               ("INVOKESTATIC", "demo/Registry", "register", port_factories.SIGNATURE), ("RETURN",)]
        row, = port_factories.discover({("demo/Registry", "<clinit>", "()V"): ops})
        self.assertIn("unconditional", row["review"])
