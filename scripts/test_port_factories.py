"""Discover literal factories without executing any initializer or supplier."""

import json
import zipfile
from unittest.mock import patch

import port_factories
import port_plan
from port_test_fixture import JavaFixture


class Factories(JavaFixture):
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

    def test_conditional_registration_cannot_be_bound_as_an_unconditional_reference(self):
        ops = [("STATIC",), ("GETSTATIC", "lib/Config", "enabled", "Z"), ("IFEQ", "6"), ("STRING", "gate"),
               ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "CONSTRUCTOR", "demo/Gate", "<init>", "()V"),
               ("INVOKESTATIC", "demo/Registry", "register", port_factories.SIGNATURE), ("RETURN",)]
        row, = port_factories.discover({("demo/Registry", "<clinit>", "()V"): ops})
        self.assertIn("unconditional", row["review"])
