"""Untrusted release code is parsed, never loaded or run."""

import io
import unittest
import zipfile
from contextlib import redirect_stderr
from unittest.mock import patch

import port_placement_probe as probe
from port_test_fixture import JavaFixture


class PlacementReader(JavaFixture):
    def test_immediate_copy_and_constant_overrides_only(self):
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
                        public static Properties ofFullCopy(BlockBehaviour b) { throw new AssertionError(); }
                        public Properties mutate() { throw new AssertionError(); }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties p) {}
                }
            """,
            "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block GRASS; }",
            "net/minecraft/world/level/block/FlowerBlock": """
                public class FlowerBlock extends Block {
                    protected FlowerBlock(net.minecraft.core.Holder h, float seconds, Properties p) { super(p); }
                }
            """,
            "net/minecraft/world/level/block/state/BlockState": "public class BlockState {}",
            "net/minecraft/world/item/context/BlockPlaceContext": "public class BlockPlaceContext {}",
            "net/minecraft/core/Holder": "public class Holder {}",
            "net/minecraft/world/effect/MobEffects": """
                public class MobEffects { public static net.minecraft.core.Holder LUCK; }
            """,
            "demo/Registry": """
                import net.minecraft.world.level.block.*;
                import net.minecraft.world.level.block.state.BlockState;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.minecraft.world.item.context.BlockPlaceContext;
                import net.minecraft.world.effect.MobEffects;
                import net.minecraft.core.Holder;
                import net.neoforged.neoforge.registries.DeferredRegister;
                class Closed extends Block {
                    Closed(Properties p) { super(p); }
                    public boolean canBeReplaced(BlockState s, BlockPlaceContext ctx) { return false; }
                }
                class Open extends Block {
                    Open(Holder h, int duration, Properties p) { super(p); }
                    public boolean canBeReplaced(BlockState s, BlockPlaceContext ctx) { return true; }
                }
                class Inherited extends Closed { Inherited(Properties p) { super(p); } }
                class Dynamic extends Block {
                    Dynamic(Properties p) { super(p); }
                    public boolean canBeReplaced(BlockState s, BlockPlaceContext ctx) { return ctx != null; }
                }
                class Wrong extends Block {
                    Wrong(Properties p) { super(p); }
                    public boolean canBeReplaced(BlockPlaceContext ctx) { return false; }
                }
                class Private extends Block {
                    Private(Properties p) { super(p); }
                    private boolean canBeReplaced(BlockState s, BlockPlaceContext ctx) { return false; }
                }
                class Static extends Block {
                    Static(Properties p) { super(p); }
                    public static boolean canBeReplaced(BlockState s, BlockPlaceContext ctx) { return false; }
                }
                class Brief extends FlowerBlock {
                    Brief(Holder h, int n, Properties p) { super(h, n, p); }
                    public boolean canBeReplaced(BlockState s, BlockPlaceContext c) { return false; }
                }
                class Longer extends FlowerBlock {
                    Longer(Holder h, int n, Properties p) { super(h, n + 1, p); }
                    public boolean canBeReplaced(BlockState s, BlockPlaceContext c) { return false; }
                }
                class Registry {
                    static final DeferredRegister<Block> B = DeferredRegister.createBlocks("demo");
                    static {
                        B.register("brief", () -> new Brief(MobEffects.LUCK, 7, Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("longer", () -> new Longer(MobEffects.LUCK, 7, Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("lossy", () -> new Brief(MobEffects.LUCK, 16777217, Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("closed", () -> new Closed(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("open", () -> new Open(MobEffects.LUCK, 7, Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("mutated", () -> new Closed(Properties.ofFullCopy(Blocks.GRASS).mutate()));
                        B.register("dynamic", () -> new Dynamic(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("inherited", () -> new Inherited(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("static", () -> new Static(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("private", () -> new Private(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("wrong", () -> new Wrong(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("dup", () -> new Closed(Properties.ofFullCopy(Blocks.GRASS)));
                        B.register("dup", () -> new Closed(Properties.ofFullCopy(Blocks.GRASS)));
                    }
                }
            """,
        })
        path = self.root / "fixture.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, file.relative_to(self.root))
        _, (found, review) = probe.index(path)
        self.assertEqual({key: row["expected"] for key, row in found.items()}, {
            "demo:closed": False, "demo:open": True,
            "demo:brief": False, "demo:longer": False, "demo:lossy": False,
        })
        self.assertEqual(found["demo:brief"]["flower_constructor"],
                         dict(mob_effect_field="LUCK", duration_argument=7))
        for key in ("demo:open", "demo:longer", "demo:lossy"):
            self.assertNotIn("flower_constructor", found[key])
        self.assertEqual(found["demo:open"]["copied"], "GRASS")
        self.assertEqual(set(review), {"demo:dynamic", "demo:dup", "demo:static", "demo:mutated", "demo:private"})
        self.assertIn("private", review["demo:private"])
        self.assertIn("ambiguous", review["demo:dup"])


    def test_versioned_classes_require_review_before_jdk(self):
        path = self.root / "shadow.jar"
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr("META-INF/versions/21/demo/Plant.class", b"not admitted")
        with patch("port_placement_probe.method_groups") as read:
            with self.assertRaisesRegex(ValueError, "versioned class members"):
                probe.index(path)
            read.assert_not_called()


class Selectors(unittest.TestCase):
    def test_cli_requires_a_separate_port_and_passes_only_selected_states(self):
        argv = ["release.jar", "--port-dir", "mods/demo", "--verify-placement", "cache/trusted",
                "--state", "demo:plant[age=0]", "--state", "demo:plant[age=1]"]
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            probe.main(argv)
        with patch("port_probe.run", return_value=1) as runner:
            self.assertEqual(probe.main(argv + ["--port-number", "28644"]), 1)
        name, package, entries, args, prepare, apply, success = runner.call_args.args
        self.assertEqual((name, package, len(entries)), ("placement", probe.PROBE, 1))
        self.assertEqual(args.select, ["demo:plant[age=0]", "demo:plant[age=1]"])
        self.assertEqual(args.port_number, 28644)
        self.assertEqual((prepare, apply, success), (probe.prepare, probe.apply_results, {"carrier match", "review"}))

    def test_exact_states_and_default_have_different_scope(self):
        found = {"demo:plant": dict(expected=False)}
        self.assertTrue(probe.queries(found, None)[0]["default_only"])
        states = ["demo:plant[half=upper]", "demo:plant[half=lower,wet=true]"]
        rows = probe.queries(found, states)
        self.assertEqual([row["path"] for row in rows], states)
        self.assertFalse(any(row["default_only"] for row in rows))
        probe.apply_results("  ok: test port_placement 0 YN\n", rows)
        self.assertEqual([row["status"] for row in rows], ["carrier difference", "carrier match"])
        self.assertEqual([row["actual"] for row in rows], [True, False])

    def test_duplicate_unknown_or_malformed_queries_are_rejected(self):
        found = {"demo:plant": dict(expected=False)}
        for states in (["demo:plant"] * 2, ["demo:rose"], ["demo:plant[]"], ["demo:plant[a=1,a=2]"],
                       ["demo:plant[a=1"], ["demo:plant[a=1\n]"], ["demo:plant[x=1]\ncmd say injected"]):
            with self.subTest(states=states), self.assertRaises(ValueError):
                probe.queries(found, states)
        with self.assertRaises(ValueError):
            probe.queries({}, None)

    def test_missing_and_invalid_replies_never_match(self):
        rows = [dict(expected=False), dict(expected=True)]
        probe.apply_results("  ok: test port_placement 0 MU\n", rows)
        self.assertEqual([row["status"] for row in rows], ["missing", "unreadable"])
        for log in ("", "  ok: test port_placement 0 N\n", "  ok: test port_placement 0 NYX\n",
                    "  ok: test port_placement 1 NY\n", "  ok: test port_placement 0 NZ\n"):
            with self.assertRaises(ValueError):
                probe.apply_results(log, rows)


if __name__ == "__main__":
    unittest.main()
