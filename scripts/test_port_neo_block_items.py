"""A matching resource path alone does not prove which registered block the item consumes."""

import unittest

import port_neo_block_items as neo


def fixture():
    rows, methods, hashes, holders = [], {}, {}, {}
    for kind, path in (("block", "crate"), ("item", "carrier")):
        registry, holder = neo.types(kind)
        owner = "demo/" + kind.title() + "s"
        root, field = (owner, "ROOT", f"L{registry};"), (owner, "ENTRY", f"L{holder};")
        holders[kind] = field
        target = neo.BLOCK if kind == "block" else "net/minecraft/world/item/BlockItem"
        base = neo.BLOCK if kind == "block" else "net/minecraft/world/item/Item"
        key = owner, "factory", f"()L{base};"
        caller = owner, "<clinit>", "()V"
        register = registry, "register", f"({neo.STRING}{neo.SUPPLIER})L{holder};"
        methods[caller] = [
            ("STATIC",), ("STRING", "demo"),
            ("INVOKESTATIC", neo.NEO, "create" + kind.title() + "s", f"({neo.STRING})L{registry};"),
            ("PUTSTATIC", *root), ("GETSTATIC", *root), ("STRING", path),
            ("LAMBDA", "get", "()" + neo.SUPPLIER, "STATIC", *key),
            ("INVOKEVIRTUAL", *register), ("PUTSTATIC", *field), ("RETURN",)]
        methods[owner, "<fields>", "-"] = [("STATIC", *f[1:]) for f in (root, field)]
        rows.append(dict(path=path, caller=caller, factory=key, register=register, opcode="INVOKEVIRTUAL",
                         shape="supplier", constructor=target, factory_source=kind[0]*64))
    item = rows[1]
    methods[item["factory"]] = [
        ("STATIC",), ("NEW", item["constructor"]), ("DUP",), ("GETSTATIC", *holders["block"]),
        ("INVOKEVIRTUAL", neo.types("block")[1], "get", "()Ljava/lang/Object;"), ("CHECKCAST", neo.BLOCK),
        ("INVOKESTATIC", "external/ItemFactory", "properties", f"()L{neo.PROPS};"),
        ("INVOKESPECIAL", item["constructor"], "<init>", f"(L{neo.BLOCK};L{neo.PROPS};)V"), ("ARETURN",)]
    for asset in ("blockstates/crate", "models/block/crate", "models/item/carrier"):
        hashes["assets", f"assets/demo/{asset}.json"] = "a"*64
    return rows, methods, hashes, holders


class NeoForgeBlockItems(unittest.TestCase):
    def test_exact_holder_links_different_ids_and_records_opaque_property_factory(self):
        rows, methods, hashes, holders = fixture()
        pair, = neo.links(rows, methods, hashes)
        self.assertEqual(("demo:crate", "demo:carrier"), (pair["block"], pair["item"]))
        self.assertEqual(holders["block"], pair["holder"])
        self.assertEqual(("external/ItemFactory", "properties", f"()L{neo.PROPS};"), pair["property_factory"])
        self.assertNotIn("block_properties", pair)
        self.assertNotIn("property_input", pair)
        item = rows[1]["factory"]
        methods[item][6:7] = neo.constructor(neo.PROPS)
        pair, = neo.links(rows, methods, hashes)
        self.assertEqual("new", pair["property_input"])
        self.assertNotIn("property_factory", pair)

    def test_refuse_wrong_holder_registry_descriptor_effect_and_unsealed_initializers(self):
        rows, methods, hashes, holders = fixture()
        block, item = rows
        source, caller = item["factory"], item["caller"]
        for method, index, edit in (
            (source, 3, ("GETSTATIC", holders["block"][0], "OTHER", holders["block"][2])),
            (source, 4, ("INVOKEVIRTUAL", neo.types("item")[1], "get", "()Ljava/lang/Object;")),
            (source, 5, ("CHECKCAST", "demo/Unknown")),
            (source, 6, ("INVOKESTATIC", "external/Factory", "make", f"(L{neo.BLOCK};)L{neo.PROPS};")),
            (source, 7, ("INVOKESPECIAL", item["constructor"], "<init>", f"(L{neo.PROPS};L{neo.BLOCK};)V")),
            (caller, 2, ("INVOKESTATIC", neo.NEO, "createBlocks", methods[caller][2][-1])),
            (caller, 6, ("LAMBDA", "get", "()" + neo.SUPPLIER, "VIRTUAL", *source)),
            (caller, 8, ("PUTSTATIC", *holders["block"])),
            (caller, 1, ("GOTO", "2")),
            ((caller[0], "<fields>", "-"), 0, ("MUTABLE", *methods[caller][3][2:])),
        ):
            altered = {**methods, method: [*methods[method][:index], edit, *methods[method][index+1:]]}
            with self.subTest(edit=edit):
                self.assertFalse(neo.links(rows, altered, hashes))
        self.assertFalse(neo.links(rows, methods, {}))
        self.assertFalse(neo.links([block, {**item, "review": "unresolved"}], methods, hashes))

    def test_refuse_ambiguous_id_even_when_second_supplier_is_opaque(self):
        rows, methods, hashes, _ = fixture()
        key = rows[0]["caller"]
        duplicate = list(methods[key][4:9])
        duplicate[2] = (*duplicate[2][:3], "CONSTRUCTOR", "demo/Other", "<init>", "()V")
        field = key[0], "OTHER_BLOCK", duplicate[-1][3]
        duplicate[-1] = ("PUTSTATIC", *field)
        methods[key][-1:-1] = duplicate
        methods[key[0], "<fields>", "-"].append(("STATIC", *field[1:]))
        self.assertFalse(neo.links(rows, methods, hashes))

    def test_discarded_duplicate_suppresses_an_otherwise_exact_link(self):
        rows, methods, hashes, _ = fixture()
        caller = rows[0]["caller"]
        duplicate = [*methods[caller][4:8], ("POP",)]
        methods[caller][-1:-1] = duplicate
        self.assertFalse(neo.links(rows, methods, hashes))

    def test_opaque_only_class_can_use_another_initializers_registry(self):
        rows, methods, hashes, _ = fixture()
        caller = rows[0]["caller"]
        root, key, _, register = methods[caller][4:8]
        other = "demo/Optional", "<clinit>", "()V"
        # No recognized factory row at all in this class. It still calls the
        # same typed register with the same literal ID, ignoring the returned holder.
        methods[other] = [("STATIC",), root, key, ("GETSTATIC", other[0], "S", neo.SUPPLIER),
                          register, ("POP",), ("RETURN",)]
        self.assertFalse(neo.links(rows, methods, hashes))
        methods[other][2] = ("STRING", "other")
        self.assertEqual(len(neo.links(rows, methods, hashes)), 1)
