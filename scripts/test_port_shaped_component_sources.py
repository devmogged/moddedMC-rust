"""Check the shaped component boundary, with no executable mod or server."""

import unittest
from types import SimpleNamespace

import port_shaped_component_sources as reader
from port_factories import discover

RECIPE = "sample/BoundUpgrade"
ITEMS = "sample/Items"
COMPONENTS = "sample/Components"
BINDING = "sample/Binding"
OUTER = ("GETSTATIC", reader.ITEMS, "ENDER_PEARL", f"L{reader.ITEM};")
DONOR = ("GETSTATIC", ITEMS, "BOUND", reader.ENTRY)
RESULT = ("GETSTATIC", ITEMS, "BOUND_GROUP", reader.ENTRY)
COMP = ("GETSTATIC", COMPONENTS, "BINDING", reader.ENTRY)
CLINIT = ITEMS, "<clinit>", "()V"
RUNTIME = ITEMS, "supplier", "()Lsample/Thing;"
CREATE = ("INVOKEINTERFACE", reader.SERVICE[3][1:-1], "create",
          f"(L{reader.MC}core/Registry;Ljava/lang/String;)L{reader.CHAMELEON};")
ROOT = ITEMS, "ITEMS", f"L{reader.CHAMELEON};"


def methods():
    cat, op = (RECIPE, "<init>", reader.CTOR), (RECIPE, reader.METHOD, reader.TYPED)
    bridge = RECIPE, reader.METHOD, reader.ERASED
    l = reader.load
    p, i, like = reader.PATTERN, reader.INGREDIENT, reader.LIKE
    m = reader.MC

    def arm(cell):
        return [l(1), ("INT", str(cell)), reader.INPUT_ITEM, ("STORE", "3")]

    ctor = [
        ("INSTANCE",), l(0), ("TEXT",), l(1), ("NEW", p), ("DUP",), ("INT", "3"), ("INT", "1"),
        ("GETSTATIC", i, "EMPTY", f"L{i};"), ("INT", "3"), ("ARRAY", i),
        *reader.ingredient(0, [OUTER]), *reader.ingredient(1, [DONOR, reader.ENTRY_GET, ("CHECKCAST", like)]),
        *reader.ingredient(2, [OUTER]),
        ("INVOKESTATIC", m + "core/NonNullList", "of", f"(Ljava/lang/Object;[Ljava/lang/Object;)L{m}core/NonNullList;"),
        ("INVOKESTATIC", "java/util/Optional", "empty", "()Ljava/util/Optional;"),
        ("INVOKESPECIAL", p, "<init>", f"(IIL{m}core/NonNullList;Ljava/util/Optional;)V"),
        ("NEW", reader.STACK), ("DUP",), RESULT, reader.ENTRY_GET, ("CHECKCAST", like), reader.NEW_STACK,
        ("INVOKESPECIAL", reader.SHAPED, "<init>", f"(Ljava/lang/String;L{reader.CATEGORY};L{p};L{reader.STACK};)V"),
        ("RETURN",),
    ]
    callback = [
        ("INSTANCE",), *arm(1), l(3), reader.EMPTY, ("IF_ACMPNE", "11"),
        *arm(4), l(3), reader.EMPTY, ("IF_ACMPNE", "18"), *arm(7), l(3),
        ("INVOKEVIRTUAL", reader.STACK, "isEmpty", "()Z"), ("IFNE", "26"),
        l(3), reader.STACK_ITEM, DONOR, reader.ENTRY_GET, ("IF_ACMPEQ", "28"), reader.EMPTY, ("ARETURN",),
        ("NEW", reader.STACK), ("DUP",), RESULT, reader.ENTRY_GET, ("CHECKCAST", like), reader.NEW_STACK, ("STORE", "4"),
        l(4), COMP, reader.ENTRY_GET, ("CHECKCAST", reader.TYPE),
        l(3), COMP, reader.ENTRY_GET, ("CHECKCAST", reader.TYPE), reader.STACK_GET, ("CHECKCAST", BINDING),
        reader.STACK_SET, ("POP",), l(4), ("ARETURN",),
    ]
    forward = [("INSTANCE",), l(0), l(1), ("CHECKCAST", reader.INPUT), l(2),
               ("INVOKEVIRTUAL", RECIPE, reader.METHOD, reader.TYPED), ("ARETURN",)]
    return {cat: ctor, op: callback, bridge: forward, (RECIPE, "<type>", reader.SHAPED): []}, {
        k: [("PUBLIC",)] for k in (cat, op, bridge)}


def holder_fixture(*, service=reader.SERVICE, duplicate=False, second_root=False):
    body = [("STATIC",), service, reader.ITEM_ROOT, ("STRING", "sample"), CREATE, ("PUTSTATIC", *ROOT),
            ("GETSTATIC", *ROOT), ("STRING", "bound"), ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC", *RUNTIME),
            ("INVOKEINTERFACE", *reader.REGISTER), ("PUTSTATIC", *DONOR[1:])]
    fields = [("STATIC", *ROOT[1:]), ("STATIC", *DONOR[2:])]
    if second_root:
        other = ITEMS, "SECOND", ROOT[2]
        fields.append(("STATIC", *other[1:]))
        body.extend([("GETSTATIC", "sample/Foreign", "REGISTRY", reader.SERVICE[3]),
                     reader.ITEM_ROOT, ("STRING", "sample"), CREATE, ("PUTSTATIC", *other)])
    else:
        other = ROOT
    if duplicate:
        # This site is intentionally not recognized as a finalized supplier.
        body.extend([("GETSTATIC", *other), ("STRING", "bound"),
                     ("GETSTATIC", ITEMS, "UNKNOWN_SUPPLIER", "Ljava/util/function/Supplier;"),
                     ("INVOKEINTERFACE", *reader.REGISTER), ("POP",)])
    body.append(("RETURN",))
    return {CLINIT: body, (ITEMS, "<fields>", "-"): fields}, {CLINIT: [("SAM", "7", "()Ljava/lang/Object;", RUNTIME[2])]}


class ShapedTransferTests(unittest.TestCase):
    def test_exact_donor_and_one_component_reach_fresh_output(self):
        hit = reader.transfer(*methods(), RECIPE)
        self.assertEqual(hit, (OUTER, DONOR[1:], RESULT[1:], COMP[1:], BINDING))
        items = {DONOR[1:]: "sample:bound", RESULT[1:]: "sample:bound_group"}
        components = {COMP[1:]: "sample:binding"}
        schema = dict(field=COMP[1:], id="sample:binding",
                      codecs={k: dict(field=(BINDING, k, "Lfixture/Codec;"), sha256="proof")
                              for k in ("persistent", "network")})
        row = reader.linked(hit, items, components, [schema])
        self.assertEqual(row["donor_index_operands"], [1, 4, 7])
        self.assertEqual(row["result_stack"], "fresh")
        self.assertEqual(row["copied_component"], "sample:binding")
        self.assertEqual(row["status"], "source_only")
        self.assertIsNone(reader.linked(hit, items, components, [schema, schema]))
        self.assertIsNone(reader.linked(hit, items, {COMP[1:]: "other:binding"}, [schema]))
        self.assertIsNone(reader.linked(hit, items, components, [schema | {"codecs": {}}]))
        self.assertIsNone(reader.linked(hit, {DONOR[1:]: "sample:bound"}, components, [schema]))

    def test_wrong_donor_result_cast_or_guard_does_not_flatten(self):
        t, s = methods()
        asm, init = (RECIPE, reader.METHOD, reader.TYPED), (RECIPE, "<init>", reader.CTOR)
        for method, pos, replacement in (
            (init, 6, ("INT", "2")), (init, 27, RESULT), (init, 39, ("GETSTATIC", reader.ITEMS, "BREAD", OUTER[3])),
            (init, 48, DONOR), (asm, 2, ("INT", "0")), (asm, 14, ("IF_ACMPNE", "17")),
            (asm, 24, RESULT), (asm, 26, ("IF_ACMPNE", "28")), (asm, 31, DONOR), (asm, 40, reader.load(4)),
            (asm, 41, ("GETSTATIC", COMPONENTS, "OTHER", reader.ENTRY)), (asm, 45, ("CHECKCAST", "sample/Other")),
            (asm, 46, reader.STACK_GET), (asm, 48, reader.load(3)),
        ):
            altered = t[method].copy()
            altered[pos] = replacement
            with self.subTest(method=method, pos=pos):
                changed = reader.transfer(t | {method: altered}, s, RECIPE)
                if pos == 45:
                    # An isolated match only records the actual cast, and must be rejected by
                    # the separate exact codec/type compatibility join.
                    self.assertEqual(changed[-1], "sample/Other")
                    self.assertIsNone(reader.linked(changed,
                        {DONOR[1:]: "sample:bound", RESULT[1:]: "sample:bound_group"},
                        {COMP[1:]: "sample:binding"}, [dict(field=COMP[1:],id="sample:binding",
                            codecs={kind:dict(field=(BINDING,"CODEC","Lfixture/Codec;"),sha256="proof")
                                    for kind in ("persistent","network")})]))
                else:
                    self.assertIsNone(changed)

    def test_three_public_exact_entry_points_and_matching_bridge_required(self):
        t, s = methods()
        for site in s:
            self.assertIsNone(reader.transfer(t, s | {site: []}, RECIPE))
        bridge = RECIPE, reader.METHOD, reader.ERASED
        altered = t[bridge].copy()
        altered[3] = ("CHECKCAST", "sample/OtherInput")
        self.assertIsNone(reader.transfer(t | {bridge: altered}, s, RECIPE))

    def test_finalized_exact_service_holder_and_opaque_duplicate_counted(self):
        tables, sites = holder_fixture()
        self.assertEqual(reader.literal_fields(tables, sites, reader.ITEM_ROOT, None, list(discover(tables))),
                         {DONOR[1:]: "sample:bound"})
        for kwargs in ({"duplicate": True}, {"duplicate": True, "second_root": True},
                       {"service": ("GETSTATIC", "sample/Foreign", "REGISTRY", reader.SERVICE[3])}):
            with self.subTest(kwargs=kwargs):
                tables, sites = holder_fixture(**kwargs)
                self.assertEqual(reader.literal_fields(tables, sites, reader.ITEM_ROOT, None, list(discover(tables))), {})
        tables, sites = holder_fixture()
        self.assertEqual(reader.literal_fields(tables, {CLINIT: []}, reader.ITEM_ROOT, None, list(discover(tables))), {})

    def test_bundled_loader_create_and_register_are_abstract_instance_methods(self):
        creator = reader.SERVICE[3][1:-1]
        api = { (c, "<factory-service>", "-"): [("INTERFACE",), ("PUBLIC",)]
               for c in reader.API - {reader.SERVICE[1]} }
        tables = {(reader.SERVICE[1], "<fields>", "-"): [("STATIC", *reader.SERVICE[2:])]}
        signatures = {(creator, "create", CREATE[3]): [("INTERFACE_INSTANCE",)],
                      reader.REGISTER: [("INTERFACE_INSTANCE",)]}
        def result(declarations, bindings):
            return reader.api_types(SimpleNamespace(tables={"--tables": tables, "--factory-services": declarations,
                                                             "--settings-facades": bindings}))
        self.assertTrue(result(api, signatures))
        self.assertFalse(result(api, signatures | {reader.REGISTER: []}))
        self.assertFalse(result(api | {(creator, "<factory-service>", "-"): [("CLASS",)]}, signatures))
