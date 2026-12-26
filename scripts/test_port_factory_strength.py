"""Only opt in to exact literal builder strengths; leave material generation closed."""

import io
import json
import unittest
import zipfile
from contextlib import redirect_stderr
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest.mock import patch

import port_batch
import port_blocks
import port_factory_strength as strength
import port_materials
import port_native
from port_test_fixture import JavaFixture


class FactoryStrength(JavaFixture):
    def test_review_cases_are_not_ordinary_generated_blocks(self):
        self.compile_fixture({
            "net/neoforged/neoforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> createBlocks(String ns) { throw new AssertionError(); }
                    public Object register(String id, Supplier<T> factory) { throw new AssertionError(); }
                }
            """,
            "net/minecraft/world/level/block/state/BlockBehaviour": """
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties of() { return new Properties(); }
                        public static Properties ofFullCopy(BlockBehaviour b) { return of(); }
                        public Properties strength(float value) { return this; }
                        public Properties strength(float a, float b) { return this; }
                        public Properties dynamic() { return this; }
                        public Properties forceSolidOn() { return this; }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties p) {}
                }
            """,
            "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block WHEAT; }",
            "demo/Registry": """
                import net.minecraft.world.level.block.*;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.neoforged.neoforge.registries.DeferredRegister;
                class Thin extends Block { Thin(Properties p) { super(p); } }
                class Mutates extends Block { Mutates(Properties p) { super(p.strength(9f)); } }
                class Registry {
                    static final DeferredRegister<Block> B = DeferredRegister.createBlocks("demo");
                    static float amount;
                    static boolean enabled;
                    private static Properties shared() {
                        return Properties.of().forceSolidOn().strength(.5f);
                    }
                    private static Properties dynamicHelper() {
                        return Properties.of().strength(amount);
                    }
                    private static Properties nested() { return shared(); }
                    static {
                        B.register("helper", () -> new Thin(shared()));
                        B.register("helper_dynamic", () -> new Thin(dynamicHelper()));
                        B.register("helper_nested", () -> new Thin(nested()));
                        B.register("helper_mutated", () -> new Mutates(shared()));
                        B.register("single", () -> new Thin(Properties.ofFullCopy(Blocks.WHEAT).strength(.2f)));
                        B.register("pair", () -> new Block(Properties.of().strength(.5f, 6f)));
                        B.register("mutable", () -> new Thin(Properties.of().strength(amount)));
                        B.register("overrides", () -> new Mutates(Properties.of().strength(1f)));
                        B.register("twice", () -> new Thin(Properties.of().strength(1f).strength(2f)));
                        B.register("unknown", () -> new Thin(Properties.of().strength(3f).dynamic()));
                        B.register("conditional", () -> new Thin(Properties.of().strength(enabled ? 1f : 2f)));
                        B.register("dup", () -> new Thin(Properties.of().strength(2f)));
                        B.register("dup", () -> new Thin(Properties.of().strength(3f)));
                    }
                }
            """,
        })
        path = self.root / "fixture.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, file.relative_to(self.root))
        with patch("port_blocks.templates", return_value=({}, {})):
            _, result = next(port_native.analyze_many([path], ("blocks", "factory_strength")))
            _, default = next(port_native.analyze_many([path], ("blocks",)))
        self.assertEqual(default, {"blocks": result["blocks"]})
        supported, skipped = result["blocks"]
        self.assertFalse(supported)
        checks, review = result["factory_strength"]
        self.assertEqual(set(checks), {"demo:single", "demo:pair", "demo:helper"})
        self.assertEqual(checks["demo:single"]["expected"], dict(hardness=.2, resistance=.2))
        self.assertEqual(checks["demo:pair"]["expected"], dict(hardness=.5, resistance=6))
        self.assertEqual(checks["demo:helper"]["expected"], dict(hardness=.5, resistance=.5))
        self.assertEqual(checks["demo:single"]["factory_strength"]["constructor"], "demo/Thin")
        self.assertEqual(checks["demo:pair"]["factory_strength"]["arguments"], "FF")
        self.assertEqual(set(review), {f"demo:{name}" for name in (
            "mutable", "overrides", "twice", "unknown", "conditional", "dup",
            "helper_dynamic", "helper_nested", "helper_mutated")})
        self.assertEqual(review["demo:dup"], "ambiguous registration")
        self.assertEqual(skipped.keys(), checks.keys() | review.keys())

    def test_invalid_constant_or_signature_is_not_an_override(self):
        p = strength.P
        for value, signature in (("nan", "F"), ("inf", "F"), ("-1", "F"), ("1", "I"), ("1", "FF")):
            code = [("NEW", port_blocks.BLOCK), ("DUP",), ("INVOKESTATIC", p, "of", f"()L{p};"),
                    ("FLOAT", value), ("INVOKEVIRTUAL", p, "strength", f"({signature})L{p};"),
                    ("INVOKESPECIAL", port_blocks.BLOCK, "<init>", strength.CTOR), ("ARETURN",)]
            with self.subTest(value=value, signature=signature), self.assertRaises(ValueError):
                strength.literal(code, {})

    def test_collision_geometry_and_sound_arguments_cannot_replace_the_builder(self):
        owner = "demo/Fence"
        call = ("INVOKESPECIAL", owner, "<init>", strength.CTOR)
        geometry = [("FLOAT", str(x)) for x in (1, 1, 16, 16, 24)]
        parent = ("INVOKESPECIAL", port_blocks.BASE + "CrossCollisionBlock", "<init>",
                  f"(FFFFFL{strength.P};)V")
        body = [("ALOAD_0",), *geometry, ("ALOAD_1",), parent, ("RETURN",)]
        self.assertTrue(strength.forwarded(call, {call[1:]: body}))
        self.assertFalse(strength.forwarded(call, {call[1:]: body[:-1] + [("ALOAD_1",), ("RETURN",)]}))
        sound = [("GETSTATIC", "demo/Sounds", "OPEN", "Ljava/util/function/Supplier;"),
                 port_blocks.GET, ("CHECKCAST",)]
        parent = ("INVOKESPECIAL", port_blocks.BASE + "FenceGateBlock", "<init>",
                  f"(L{strength.P};{strength.SOUND_EVENT}{strength.SOUND_EVENT})V")
        body = [("ALOAD_0",), ("ALOAD_1",), *sound, *sound, parent, ("RETURN",)]
        self.assertTrue(strength.forwarded(call, {call[1:]: body}))
        body[2] = ("GETSTATIC", "demo/Sounds", "OPEN", f"L{strength.P};")
        self.assertFalse(strength.forwarded(call, {call[1:]: body}))

    def test_only_literal_values_are_compared_even_with_another_tag_provider(self):
        expected = dict(hardness=.2, resistance=.2)
        row = dict(path="demo:thin", expected=expected, factory_strength={"arguments": "F"})
        groups = [[row]]
        with patch("port_blocks.mining_members", return_value=({"demo:thin"}, True)):
            port_materials.reconcile([row], SimpleNamespace(), [])
        self.assertEqual(row["expected"], dict(hardness=.2, resistance=.2))
        steps = port_materials.commands(groups)
        self.assertLess(steps.index("cmd setblock 1032 239 1032 minecraft:dirt"),
                        steps.index("cmd setblock 1032 240 1032 demo:thin"))
        port_materials.apply_results("  ok: port_materials 0 .2 0 15 1111111 13\n", groups)
        self.assertEqual(row["observed"]["map_color"], 13)
        self.assertEqual(row["differences"], ["resistance"])
        self.assertEqual(row["status"], "differs")

    def test_reviewed_material_policy_keeps_one_ordinary_probe(self):
        with TemporaryDirectory() as directory:
            port = Path(directory)
            (port / "material-rules.json").write_text(json.dumps({"namespace": "demo"}))
            entries = [{"port": str(port), "jar": "fixture.jar"}]
            release = SimpleNamespace(issues={}, data={}, sha256="0" * 64)
            literal_row = dict(path="demo:thin", expected=dict(hardness=.2, resistance=.2),
                               factory_strength={"arguments": "F"})
            data = {"blocks": ({}, {"demo:thin": "unsupported factory"}),
                    "factory_strength": ({"demo:thin": literal_row}, {})}
            spec = {"thin": dict(hardness=.2, resistance=.2)}
            with (patch("port_native.analyze_many", return_value=()),
                  patch("port_probe.stage_releases", return_value=[({}, release, data)]),
                  patch("port_registrate.material_specs", return_value=spec),
                  patch("port_blocks.mining_members", return_value=(set(), True)),
                  patch("port_materials.build", side_effect=lambda _, checks: [[row] for row in checks])):
                reports, groups = port_materials.prepare(entries, port, {}, ["demo:thin"], [],
                                                          factory_strength=True)
            self.assertEqual(len(groups), 1)
            self.assertEqual(groups[0][0]["path"], "demo:thin")
            self.assertNotIn("factory_strength", groups[0][0])
            self.assertEqual(reports[0]["review"]["demo:thin"], "unsupported factory")

    def test_cli_opt_in_requires_material_probe(self):
        error = io.StringIO()
        with redirect_stderr(error), self.assertRaises(SystemExit):
            port_batch.parse_args(["demo.json", "--factory-strength"])
        self.assertIn("--factory-strength requires --verify-blocks", error.getvalue())
        _, args, _ = port_batch.parse_args(["demo.json", "--verify-blocks", "local"])
        self.assertFalse(args.factory_strength)
        with self.assertRaisesRegex(ValueError, "block declarations"):
            next(port_native.analyze_many([], ("factory_strength",)))


if __name__ == "__main__":
    unittest.main()
