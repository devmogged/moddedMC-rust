"""Typed guard evidence preserves control flow without claiming inherited behavior."""

import unittest

import port_mob_bucket_use as use
from port_items import Registrations, method_groups
from port_test_fixture import JavaFixture


class BucketUseWitness(unittest.TestCase):
    def test_equivalent_non_block_fallback_shapes_and_guard_refusals(self):
        owner = "example/GuardedBucket"
        for explicit in (False, True):
            ops = use.expected_use(owner, explicit_miss=explicit)
            result = use.audit(owner, ops, {"use"}, {})
            self.assertEqual(result["guards"], {
                "hit_cell": "Level.mayInteract", "adjacent_face_cell": "Player.mayUseItemAt"
            })
            self.assertEqual(result["content_call"], {
                "method": "checkExtraContent", "target": "adjacent_face_cell"
            })
            self.assertFalse(result["direct_fluid_write"])
            self.assertEqual(result["non_block_hit"], "delegates to MobBucketItem.use")
            permission = next(i for i, op in enumerate(ops) if len(op) == 4 and op[2] == "mayUseItemAt")
            content = next(i for i, op in enumerate(ops) if len(op) == 4 and op[2] == "checkExtraContent")
            for offset, replacement in (
                    (permission - 3, ("LOAD", "6")),  # Compare permission on the hit rather than adjacent cell.
                    (permission + 1, ("IFNE", str(int(ops[permission + 1][1]) + 1))),
                    (content - 1, ("LOAD", "6")),
                    (content, ("INVOKEVIRTUAL", *ops[content][1:2], "other", ops[content][3])),
                    (content + 2, ("INSTANCEOF", use.PLAYER))):
                with self.subTest(explicit=explicit, replacement=replacement):
                    self.assertIsNone(use.audit(owner, [*ops[:offset], replacement, *ops[offset+1:]], {"use"}, {}))
            self.assertIsNone(use.audit(owner, ops, {"use", "checkExtraContent"}, {}))
            for path in (f"META-INF/versions/25/{owner}.class", f"META-INF/versions/25/{use.BUCKET}.class",
                         f"{use.BUCKET}.class", f"{use.LEVEL}.class"):
                with self.subTest(shadow=path):
                    self.assertIsNone(use.audit(owner, ops, {"use"}, {("class", path): "fake"}))


class ItemUseReader(JavaFixture):
    def test_opt_in_reader_types_instanceof_and_omits_other_methods(self):
        source = {
            use.LEVEL: "public class Level {}",
            use.PLAYER: "public class Player {}",
            use.SERVER_PLAYER: f"public class ServerPlayer extends {use.PLAYER.replace('/', '.')} {{}}",
            use.HAND: "public class InteractionHand {}",
            use.RESULT: "public class InteractionResultHolder {}",
            "example/Item": """import net.minecraft.server.level.ServerPlayer;
                import net.minecraft.world.InteractionHand;
                import net.minecraft.world.InteractionResultHolder;
                import net.minecraft.world.entity.player.Player;
                import net.minecraft.world.level.Level;
                public class Item {
                    public InteractionResultHolder use(Level level, Player player, InteractionHand hand) {
                        return player instanceof ServerPlayer ? new InteractionResultHolder() : null;
                    }
                    public InteractionResultHolder unobserved(Level level, Player player, InteractionHand hand) {
                        return new InteractionResultHolder();
                    }
                }""",
        }
        self.compile_fixture(source)
        reader = Registrations()
        reader.markers = (b"ServerPlayer",)
        reader("class", "example/Item.class", (self.root / "example/Item.class").read_bytes())
        base, = method_groups([reader], "--tables")
        typed, = method_groups([reader], "--guarded-item-use")
        callback = "example/Item", "use", use.USE
        self.assertEqual(set(typed), {callback})
        self.assertIn(("INSTANCEOF", use.SERVER_PLAYER), typed[callback])
        self.assertIn(("INSTANCEOF",), base[callback])
