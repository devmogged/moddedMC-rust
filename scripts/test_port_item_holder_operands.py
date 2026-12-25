"""Source-table proofs only; no mod bytecode or game server is executed."""

import unittest

import port_item_holder_operands as proof

MOD = "example/Registry"
PARENT = proof.ITEM
ITEM = "example/Ring"
PROP = proof.PROPS
CALLER = MOD, "<clinit>", "()V"
FRAME = ITEM, "<init>", proof.MAKE
REGISTRY = MOD, "ITEMS", f"L{proof.CHAMELEON};"
KEY = MOD, "KEY", proof.ENTRY
RING = MOD, "RING", proof.ENTRY
TARGET = MOD, "key", f"()L{PARENT};"
FACTORY = MOD, "ring", f"()L{ITEM};"
FIELD = ITEM, "key", proof.ENTRY
CREATE = ("INVOKEINTERFACE", proof.SERVICE[3][1:-1], "create",
          f"(Lnet/minecraft/core/Registry;Ljava/lang/String;)L{proof.CHAMELEON};")
CONSTRUCTOR = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"),
               ("INVOKESPECIAL", PARENT, "<init>", f"(L{PROP};)V"),
               ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", *FIELD), ("RETURN",)]
SITE = [("STATIC",), ("NEW", ITEM), ("DUP",), ("GETSTATIC", *KEY), ("NEW", PROP),
        ("DUP",), ("INVOKESPECIAL", PROP, "<init>", "()V"), ("INT", "1"), proof.STACK,
        ("INVOKESPECIAL", ITEM, "<init>", proof.MAKE), ("ARETURN",)]
SEALS = {("class", c + ".class"): "seal" for c in (MOD, ITEM, *proof.API)}


def root(field=REGISTRY, service=proof.SERVICE):
    return [service, proof.ITEMS, ("STRING", "example"), CREATE, ("PUTSTATIC", *field)]


def register(name, result, factory, registry=REGISTRY):
    return [("GETSTATIC", *registry), ("STRING", name),
            ("LAMBDA", "get", "()" + proof.SUPPLIER, "STATIC", *factory),
            ("INVOKEINTERFACE", *proof.REGISTER), ("PUTSTATIC", *result)]


def metadata():
    return {CALLER: [("SAM", "7", "()Ljava/lang/Object;", TARGET[2]),
                     ("SAM", "12", "()Ljava/lang/Object;", FACTORY[2])],
            FRAME: [("PUBLIC",)], (ITEM, "<factory-service>", "-"): [("CLASS",), ("PUBLIC",)]}


def tables():
    return {CALLER: [("STATIC",), *root(), *register("drawer_key", KEY, TARGET),
                     *register("keyring", RING, FACTORY), ("RETURN",)],
            (MOD, "<fields>", "-"): [("STATIC", *f[1:]) for f in (REGISTRY, KEY, RING)],
            (ITEM, "<type>", PARENT): [], FRAME: CONSTRUCTOR,
            (ITEM, "<fields>", "-"): [("INSTANCE", *FIELD[1:])]}


def rows(table=None, sites=None, body=SITE, seals=SEALS):
    table = tables() if table is None else table
    sites = metadata() if sites is None else sites
    allocation = proof.allocation(FACTORY, body)
    return proof.link(proof.registration_sites(table, sites), {FACTORY: allocation}, table, sites, seals)


class ItemHolderOperandTests(unittest.TestCase):
    def test_named_prior_holder_and_explicit_null_are_distinct(self):
        base = rows()["example:keyring"]
        self.assertEqual(base["reference_id"], "example:drawer_key")
        self.assertEqual(base["reference_holder"], KEY)
        self.assertEqual(base["stored_field"], FIELD)
        self.assertEqual(base["stacks_to_operand"], 1)
        self.assertEqual(base["register_instruction"], 13)
        self.assertEqual(base["status"], "source_only")
        self.assertEqual(base["native_generation"], "not_generated")
        bare = rows(body=SITE[:3] + [("ACONST_NULL",)] + SITE[4:])["example:keyring"]
        self.assertIsNone(bare["reference_id"])
        self.assertIsNone(bare["reference_holder"])

    def test_literal_collision_counts_discarded_and_foreign_service_sites(self):
        t = tables()
        opaque = ("GETSTATIC", MOD, "UNKNOWN_FACTORY", proof.SUPPLIER)
        t[CALLER] = [*t[CALLER][:-1], ("GETSTATIC", *REGISTRY), ("STRING", "drawer_key"), opaque,
                     ("INVOKEINTERFACE", *proof.REGISTER), ("POP",), ("RETURN",)]
        self.assertEqual(rows(t), {})

        t = tables()
        other = MOD, "OTHER", REGISTRY[2]
        bad = ("GETSTATIC", "example/Foreign", "REGISTRY", proof.SERVICE[3])
        t[(MOD, "<fields>", "-")] += [("STATIC", *other[1:])]
        t[CALLER] = [*t[CALLER][:-1], *root(other, bad), ("GETSTATIC", *other),
                     ("STRING", "keyring"), opaque, ("INVOKEINTERFACE", *proof.REGISTER),
                     ("POP",), ("RETURN",)]
        self.assertEqual(rows(t), {})

        t = tables()
        t[CALLER] = [("STATIC",), *root(REGISTRY, bad), *t[CALLER][6:]]
        self.assertEqual(rows(t), {})
        t = tables()
        t[CALLER] = [*t[CALLER][:5], ("RETURN",), *t[CALLER][5:]]
        self.assertEqual(rows(t), {})

    def test_earlier_same_registry_and_final_holder_only(self):
        wrong = SITE[:3] + [("GETSTATIC", MOD, "FIELD_WITH_SIMILAR_NAME", proof.ENTRY)] + SITE[4:]
        self.assertEqual(rows(body=wrong), {})
        t = tables()
        t[CALLER] = [("STATIC",), *root(), *register("keyring", RING, FACTORY),
                     *register("drawer_key", KEY, TARGET), ("RETURN",)]
        s = metadata()
        s[CALLER] = [("SAM", "12", "()Ljava/lang/Object;", TARGET[2]),
                     ("SAM", "7", "()Ljava/lang/Object;", FACTORY[2])]
        self.assertEqual(rows(t, s), {})
        t = tables()
        t[(MOD, "<fields>", "-")] = [("STATIC", *f[1:]) for f in (REGISTRY, RING)]
        self.assertEqual(rows(t), {})
        # If a distinct verified registry owns the referenced holder, do not redirect it.
        t = tables()
        other = MOD, "OTHER", REGISTRY[2]
        t[(MOD, "<fields>", "-")] += [("STATIC", *other[1:])]
        t[CALLER] = [("STATIC",), *root(), *root(other), *register("drawer_key", KEY, TARGET, other),
                     *register("keyring", RING, FACTORY), ("RETURN",)]
        s = metadata()
        s[CALLER] = [("SAM", "12", "()Ljava/lang/Object;", TARGET[2]),
                     ("SAM", "17", "()Ljava/lang/Object;", FACTORY[2])]
        self.assertEqual(rows(t, s), {})

    def test_factory_flags_same_receiver_properties_and_canonical_class_hashes(self):
        for position, operation in (
            (2, ("NOP",)), (3, ("LOAD", "0")), (7, ("INT", "0")), (7, ("INT", "65")),
            (8, ("INVOKEVIRTUAL", "example/Other", "stacksTo", proof.STACK[3])),
            (9, ("INVOKESPECIAL", "example/Foreign", "<init>", proof.MAKE)),
        ):
            with self.subTest(position=position, operation=operation):
                self.assertEqual(rows(body=SITE[:position] + [operation] + SITE[position+1:]), {})
        for position, operation in ((1, ("LOAD", "1")), (2, ("LOAD", "1")), (5, ("LOAD", "2"))):
            with self.subTest(position=position, operation=operation):
                t = tables()
                t[FRAME] = CONSTRUCTOR[:position] + [operation] + CONSTRUCTOR[position+1:]
                self.assertEqual(rows(t), {})
        self.assertEqual(rows(sites=metadata() | {FRAME: []}), {})
        self.assertEqual(rows(sites=metadata() | {CALLER: metadata()[CALLER][:1]}), {})
        self.assertEqual(rows(tables() | {(ITEM, "<fields>", "-"): []}), {})
        self.assertEqual(rows(tables() | {(ITEM, "mutator", "(I)V"): [("PUTFIELD", *FIELD)]}), {})
        self.assertEqual(rows(seals={k: v for k, v in SEALS.items() if k[1] != ITEM + ".class"}), {})

    def test_bundled_chameleon_declarations_are_exact(self):
        creator = proof.SERVICE[3][1:-1]
        create = (creator, *CREATE[2:])
        flags = {(c, "<factory-service>", "-"): [("INTERFACE",), ("PUBLIC",)]
                 for c in proof.API - {proof.SERVICE[1]}}
        declared = {create: [("INTERFACE_INSTANCE",)], proof.REGISTER: [("INTERFACE_INSTANCE",)]}
        fields = {(proof.SERVICE[1], "<fields>", "-"): [("STATIC", *proof.SERVICE[2:])]}
        self.assertTrue(proof.is_api(fields, flags, declared))
        self.assertFalse(proof.is_api({}, flags, declared))
        self.assertFalse(proof.is_api(fields, flags | {(creator, "<factory-service>", "-"): [("CLASS",)]}, declared))
        self.assertFalse(proof.is_api(fields, flags, declared | {proof.REGISTER: []}))
