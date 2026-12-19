"""Source-only bucket tuples refuse ambiguous or replaced registry and constructor operands."""

import unittest

import port_mob_bucket_sources as buckets


class MobBucketWitness(unittest.TestCase):
    def test_platform_forwarding_keeps_argument_order_and_registry_kind(self):
        b = buckets
        root = "demo/Actual", "<clinit>", "()V"
        field = "demo/Actual", "ITEMS", b.REG
        bridge = "demo/Bridge", "register", b.BRIDGE
        target = "demo/Actual", "register", b.BRIDGE
        m = {
            root: [("STATIC",), ("GETSTATIC", b.REGISTRY, "ITEM", b.KEY), ("STRING", "demo"),
                   ("INVOKESTATIC", b.NEO, "create", f"({b.KEY}{b.STRING}){b.REG}"),
                   ("PUTSTATIC", *field), ("RETURN",)],
            (root[0], "<fields>", "-"): [("STATIC", *field[1:])],
            bridge: [("STATIC",), b.load(0), b.load(1), ("INVOKESTATIC", *target), ("ARETURN",)],
            target: [("STATIC",), ("GETSTATIC", *field), b.load(0), b.load(1), b.REGISTER, ("ARETURN",)],
        }
        self.assertEqual(b.item_registry(m, bridge), ("demo", field, target))
        for unique_site in ("demo/Release", "demo/Other"):
            m[unique_site, "<clinit>", "()V"] = [
                ("STATIC",), ("STRING", "bucket"),
                ("GETSTATIC", unique_site, "OPAQUE", b.SUPPLIER),
                ("INVOKESTATIC", *bridge), ("POP",), ("RETURN",)]
        _, counts = b.item_sites(m)
        self.assertEqual(counts["demo:bucket"], 2)

        for owner, position, replacement in (
            (bridge, 1, b.load(1)),
            (target, 3, b.load(0)),
            (root, 1, ("GETSTATIC", b.REGISTRY, "BLOCK", b.KEY)),
            (root, 2, ("STRING", "minecraft")),
            ((root[0], "<fields>", "-"), 0, ("MUTABLE", *field[1:])),
        ):
            edit = {**m, owner: [*m[owner][:position], replacement, *m[owner][position+1:]]}
            with self.subTest(replacement=replacement):
                self.assertIsNone(b.item_registry(edit, bridge))

    def test_bucket_constructor_captures_not_infers_typed_inputs(self):
        b = buckets
        owner = "demo/BlueBucket"
        field = "demo/Creatures", "ACTUAL", f"L{b.ARCH_HOLDER};"
        code = [("STATIC",), ("NEW", owner), ("DUP",), ("GETSTATIC", *field),
                ("INVOKEINTERFACE", b.ARCH_HOLDER, "get", "()Ljava/lang/Object;"),
                ("CHECKCAST", b.entities.TYPE),
                ("GETSTATIC", b.MATERIAL + "Fluids", "WATER", f"L{b.MATERIAL}FlowingFluid;"),
                ("GETSTATIC", b.SOUNDS + "SoundEvents", "BUCKET_EMPTY", f"L{b.SOUNDS}SoundEvent;"),
                *b.constructor(b.PROPS), ("INT", "1"),
                ("INVOKEVIRTUAL", b.PROPS, "stacksTo", f"(I)L{b.PROPS};"),
                ("GETSTATIC", b.MC + "core/component/DataComponents", "BUCKET_ENTITY_DATA", f"L{b.COMPONENT};"),
                ("GETSTATIC", b.CUSTOM, "EMPTY", f"L{b.CUSTOM};"),
                ("INVOKEVIRTUAL", b.PROPS, "component", f"(L{b.COMPONENT};Ljava/lang/Object;)L{b.PROPS};"),
                ("INVOKESPECIAL", owner, "<init>", b.CTOR), ("ARETURN",)]
        proof = b.bucket_arguments(code, owner)
        self.assertEqual(proof["entity_holder"], field)
        self.assertEqual(proof["fluid_operand"][1], "WATER")
        self.assertEqual(proof["sound_operand"][1], "BUCKET_EMPTY")
        self.assertEqual(proof["stack_limit"], 1)
        self.assertEqual(proof["component_default"][1], "EMPTY")
        for pos, edit in ((5, ("CHECKCAST", "demo/Other")), (11, ("INT", "0")),
                          (13, ("GETSTATIC", b.MC + "core/component/DataComponents", "CUSTOM_DATA", f"L{b.COMPONENT};")),
                          (14, ("GETSTATIC", b.CUSTOM, "FILLED", f"L{b.CUSTOM};")),
                          (16, ("INVOKESPECIAL", "demo/Other", "<init>", b.CTOR))):
            with self.subTest(edit=edit):
                self.assertIsNone(b.bucket_arguments([*code[:pos], edit, *code[pos+1:]], owner))
