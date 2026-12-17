"""Architectury links follow a typed holder, never a coincidentally matching item name."""

import unittest

import port_arch_factories as arch


def example():
    a, b, c = "demo/Roots", "demo/Blocks", "demo/Items"
    registry = f"L{arch.REGISTER};"
    holder = f"L{arch.ARCH_HOLDER};"
    reg = {kind: (a, kind.upper(), registry) for kind in ("block", "item")}
    holders = {"block": (b, "SURFACE", holder), "item": (c, "PLACER", holder)}
    constructors = {"block": "net/minecraft/world/level/block/WaterlilyBlock",
                    "item": "net/minecraft/world/item/PlaceOnWaterBlockItem"}
    paths = {"block": "floating_reed", "item": "reed_raft"}
    m, rows, hashes = {}, [], {}
    root = [("STATIC",)]
    for kind, field in reg.items():
        root.extend((("STRING", "demo"), ("GETSTATIC", arch.REGISTRIES, kind.upper(), arch.KEY),
                     arch.CREATE, ("PUTSTATIC", *field)))
    m[a, "<clinit>", "()V"] = [*root, ("RETURN",)]
    m[a, "<fields>", "-"] = [("STATIC", *f[1:]) for f in reg.values()]
    factory = {}
    for kind, owner in (("block", b), ("item", c)):
        target = arch.BLOCK if kind == "block" else "net/minecraft/world/item/Item"
        function = owner, "create", f"()L{target};"
        wrapper = owner, "register", f"({arch.STRING}{arch.SUPPLIER}){holder}"
        caller = owner, "<clinit>", "()V"
        box = holders[kind]
        m[wrapper] = [("STATIC",), ("GETSTATIC", *reg[kind]), ("STRING", "demo"), ("LOAD", "0"),
                      arch.NAME, ("LOAD", "1"), arch.ENTER, ("ARETURN",)]
        m[caller] = [("STATIC",), ("STRING", paths[kind]), ("LAMBDA", "get", "()" + arch.SUPPLIER, "STATIC", *function),
                     ("INVOKESTATIC", *wrapper), ("PUTSTATIC", *box), ("RETURN",)]
        m[owner, "<fields>", "-"] = [("STATIC", *box[1:])]
        factory[kind] = function
        rows.append(dict(path=paths[kind], caller=caller, register=wrapper, opcode="INVOKESTATIC", factory=function,
                         shape="supplier", constructor=constructors[kind], factory_source="a" * 64))
    copy = (b, "copy", f"(L{arch.BLOCK};)L{arch.PROPERTIES};")
    m[copy] = [("STATIC",), ("LOAD", "0"),
               ("INVOKESTATIC", arch.PROPERTIES, "ofFullCopy", f"(L{arch.BEHAVIOUR};)L{arch.PROPERTIES};"), ("ARETURN",)]
    m[factory["block"]] = [
        ("STATIC",), ("NEW", constructors["block"]), ("DUP",),
        ("GETSTATIC", "net/minecraft/world/level/block/Blocks", "LILY_PAD", f"L{arch.BLOCK};"),
        ("INVOKESTATIC", *copy), ("INVOKEVIRTUAL", arch.PROPERTIES, "noCollission", f"()L{arch.PROPERTIES};"),
        ("INVOKESPECIAL", constructors["block"], "<init>", f"(L{arch.PROPERTIES};)V"), ("ARETURN",)]
    m[factory["item"]] = [
        ("STATIC",), ("NEW", constructors["item"]), ("DUP",), ("GETSTATIC", *holders["block"]),
        ("INVOKEINTERFACE", arch.ARCH_HOLDER, "get", "()Ljava/lang/Object;"), ("CHECKCAST", arch.BLOCK),
        *arch.constructor(arch.PROPS),
        ("INVOKESPECIAL", constructors["item"], "<init>", f"(L{arch.BLOCK};L{arch.PROPS};)V"), ("ARETURN",)]
    for path in ("blockstates/floating_reed.json", "models/block/floating_reed.json", "models/item/reed_raft.json"):
        hashes["assets", "assets/demo/" + path] = "b" * 64
    return m, rows, hashes, reg, holders, copy


class ArchitecturyLinks(unittest.TestCase):
    def test_different_paths_pair_only_through_exact_holder(self):
        m, rows, hashes, reg, field, _ = example()
        pair, = arch.links(rows, m, hashes)
        self.assertEqual((pair["block"], pair["item"]), ("demo:floating_reed", "demo:reed_raft"))
        self.assertEqual(pair["holder"], field["block"])
        self.assertEqual(pair["block_registry"], reg["block"])
        self.assertEqual(pair["item_registry"], reg["item"])
        self.assertEqual(pair["block_properties"]["template"], "minecraft:lily_pad")
        self.assertNotIn("constructor", pair)

    def test_pins_literal_helpers_declared_fields_and_asset_evidence(self):
        m, rows, hashes, reg, field, _ = example()
        item = rows[1]
        f, w = item["factory"], item["register"]
        cases = [
            (f, 3, ("GETSTATIC", *field["item"])),  # Same holder type, wrong declaration.
            (f, 5, ("CHECKCAST", "demo/Other")),
            (w, 1, ("GETSTATIC", *reg["block"])),
            (w, 2, ("STRING", "other")),
            (w, 5, ("LOAD", "0")),  # The wrapper substitutes a different argument.
            (item["caller"], 4, ("PUTSTATIC", *field["block"])),
            ((field["block"][0], "<fields>", "-"), 0, ("MUTABLE", *field["block"][1:])),
        ]
        for k, i, replacement in cases:
            bad = {**m, k: [*m[k][:i], replacement, *m[k][i+1:]]}
            with self.subTest(edit=replacement):
                self.assertEqual(arch.links(rows, bad, hashes), [])
        self.assertEqual(arch.links(rows + [item], m, hashes), [])
        self.assertEqual(arch.links(rows, m, {}), [])

    def test_opaque_properties_do_not_change_the_verified_holder(self):
        m, rows, hashes, _, _, copy = example()
        m[copy] = [("STATIC",), ("?",)]
        pair, = arch.links(rows, m, hashes)
        self.assertNotIn("block_properties", pair)
        self.assertIn("review", pair)
