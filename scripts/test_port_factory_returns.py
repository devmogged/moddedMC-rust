"""Review supplier return sites without admitting them as constructors."""

import zipfile

import port_factories
from port_test_fixture import JavaFixture


class ReturnEvidence(JavaFixture):
    def test_read_callback_and_call_locations_are_not_bindings(self):
        self.compile_fixture({"demo/Named": """
            import java.util.function.Supplier;
            public class Named {
                static class Value {}
                interface Callback { Value read(); }
                interface Factory { Value make(); }
                static class Builder {
                    static Builder of(Value value, Value[] others) { throw new AssertionError(); }
                    Builder configure(Value value) { throw new AssertionError(); }
                    Value build(Object typed) { throw new AssertionError(); }
                }
                static Value create(Supplier<Value> input) { throw new AssertionError(); }
                static Value current;
                static Factory service;
                static <T> void add(String key, Supplier<T> supplier) { throw new AssertionError(); }
                static void untyped(String key, Supplier<?> supplier) { throw new AssertionError(); }
                static {
                    add("alias", () -> current);
                    untyped("erased", () -> current);
                    add("callback", () -> (Callback) () -> current);
                    add("result", () -> Builder.of(service.make(), new Value[]{current}).build(null));
                    add("wrapped", () -> create(() -> current));
                    add("direct", () -> service.make());
                    add("fresh", () -> new Builder().configure(current).build(null));
                    add("ambiguous", () -> current == null ? service.make() : current);
                    add("writes", () -> { current = service.make(); return current; });
                    add("opaque", () -> (Callback) () -> service.make());
                    add("real", Value::new);
                }
                static void deferred() { add("late", () -> current); }
            }
        """})
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.rglob("*.class"):
                archive.write(path, path.relative_to(self.root))
        report, _ = port_factories.scan(jar)
        rows = {row["path"]: row for row in report["factories"]}
        owner = "demo/Named"
        value = "Ldemo/Named$Value;"
        field = ("GETSTATIC", owner, "current", value)
        self.assertEqual(rows["alias"]["return_site"], field)
        self.assertEqual(rows["late"]["return_site"], field)
        self.assertEqual(rows["late"]["review"], "outside an unconditional class initializer")
        callback = rows["callback"]
        self.assertEqual(callback["return_site"][:4], ("LAMBDA", "read", "()Ldemo/Named$Callback;", "STATIC"))
        self.assertEqual(callback["callback_field"], field)
        result = rows["result"]
        self.assertEqual(result["return_site"], ("INVOKEVIRTUAL", owner + "$Builder", "build",
                                                 "(Ljava/lang/Object;)" + value))
        self.assertEqual([op[2] for op in result["preceding_calls"]], ["make", "of"])
        self.assertEqual(result["reads"], [field[1:], (owner, "service", "Ldemo/Named$Factory;")])
        self.assertEqual(rows["wrapped"]["return_site"][:3], ("INVOKESTATIC", owner, "create"))
        self.assertNotIn("callback_field", rows["wrapped"])
        self.assertEqual(rows["direct"]["return_site"][:3], ("INVOKEINTERFACE", owner + "$Factory", "make"))
        fresh = rows["fresh"]
        self.assertEqual(fresh["return_site"], result["return_site"])
        self.assertEqual([op[2] for op in fresh["preceding_calls"]], ["<init>", "configure"])
        self.assertEqual(fresh["reads"], [field[1:]])
        for key in ("alias", "late", "result", "callback", "fresh", "direct", "wrapped"):
            row = rows[key]
            self.assertTrue(row["shape"].startswith("review-"))
            self.assertTrue(row["review"])
            self.assertEqual(row["factory_source"], rows["alias"]["factory_source"])
            self.assertEqual(len(row["factory_source"]), 64)
            self.assertNotIn("constructor", row)
            self.assertNotIn("source", row)
            self.assertFalse(port_factories.reviewed(row, "demo.Named$Value", "add", "demo"))
            with self.assertRaisesRegex(ValueError, "indirect factory"):
                port_factories.resolve_group(report, {}, owner, "demo", dict(method="add", bindings={}), [key])
        for key in ("ambiguous", "writes", "opaque", "erased", "real"):
            self.assertNotIn("return_site", rows[key])
        self.assertEqual(rows["real"]["shape"], "reference")

    def test_refuse_unavailable_unknown_or_mismatched_returns(self):
        desc = "()Ldemo/Type;"
        handle = ("LAMBDA", "get", "()" + port_factories.SUPPLIER, "STATIC", "demo/Owner", "factory", desc)
        field = ("GETSTATIC", "demo/Holder", "VALUE", "Ldemo/Type;")
        callback = ("LAMBDA", "get", desc, "STATIC", "demo/Owner", "read", desc)
        call = ("INVOKESTATIC", "demo/Builder", "finish", desc)

        def method(*ops):
            return [("STATIC",), *ops, ("ARETURN",)]

        body = method(field)
        for code, methods in [
            (method(field[:3] + ("Lother;",)), {}),
            (method(("GETSTATIC", "?", "VALUE", "Ldemo/Type;")), {}),
            (method(callback), {}),
            (method(callback), {callback[4:]: method(call)}),
            (method(callback), {callback[4:]: method(field[:3] + ("Lother;",))}),
            (method(callback[:2] + ("(I)Ldemo/Type;",) + callback[3:]), {callback[4:]: body}),
            (method(("NEW", "demo/Other"), ("DUP",), ("INVOKESPECIAL", "demo/Other", "<init>", "()V"),
                    ("INVOKEVIRTUAL", "demo/Builder", "finish", desc)), {}),
            (method(call[:3] + ("()Lother;",)), {}),
            (method(("?",), call), {}),
            (method(("ARETURN",), call), {}),
            (method(*([field] * 30), call), {}),
        ]:
            with self.subTest(code=code):
                row = port_factories.implementation(handle, {handle[4:]: code, **methods})
                self.assertNotIn("return_site", row)
                self.assertNotIn("constructor", row)
                self.assertIn("review", row)
