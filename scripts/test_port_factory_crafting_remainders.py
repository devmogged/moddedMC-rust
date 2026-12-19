import unittest

from port_factory_crafting_remainders import BRIDGE, INPUT, LIST, METHOD, STACK, TAG, TYPED, retained_tag_field, review
from port_factory_holdout import summarize

OWNER = "fixture/CopyRemainderRecipe"
FIELD = ("fixture/IngredientTags", "REUSABLE", TAG)
PUBLIC = {(OWNER, METHOD, d): [("PUBLIC",)] for d in (BRIDGE, TYPED)}


def tables():
    return {
        (OWNER, METHOD, BRIDGE): [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("CHECKCAST", INPUT),
            ("INVOKEVIRTUAL", OWNER, METHOD, TYPED), ("ARETURN",),
        ],
        (OWNER, METHOD, TYPED): [
            ("INSTANCE",), ("LOAD", "1"), ("INVOKEVIRTUAL", INPUT, "size", "()I"),
            ("GETSTATIC", STACK, "EMPTY", f"L{STACK};"),
            ("INVOKESTATIC", LIST, "withSize", f"(ILjava/lang/Object;)L{LIST};"),
            ("STORE", "2"), ("INT", "0"), ("STORE", "3"),
            ("LOAD", "3"), ("LOAD", "2"), ("INVOKEVIRTUAL", LIST, "size", "()I"),
            ("IF_ICMPGE", "27"), ("LOAD", "1"), ("LOAD", "3"),
            ("INVOKEVIRTUAL", INPUT, "getItem", f"(I)L{STACK};"), ("STORE", "4"),
            ("LOAD", "4"), ("GETSTATIC", *FIELD), ("INVOKEVIRTUAL", STACK, "is", f"({TAG})Z"),
            ("IFEQ", "25"), ("LOAD", "2"), ("LOAD", "3"), ("LOAD", "4"),
            ("INVOKEVIRTUAL", STACK, "copy", f"()L{STACK};"),
            ("INVOKEVIRTUAL", LIST, "set", "(ILjava/lang/Object;)Ljava/lang/Object;"),
            ("POP",), ("INC", "3", "1"), ("GOTO", "7"), ("LOAD", "2"), ("ARETURN",),
        ],
    }


class CraftingRemainderProof(unittest.TestCase):
    def test_exact_slot_and_original_stack_are_source_review_only(self):
        self.assertEqual(retained_tag_field(OWNER, tables(), PUBLIC), FIELD)
        row = review(OWNER, tables(), PUBLIC, {("class", OWNER + ".class"): "source-sha"}, set())
        self.assertEqual(row["tag_field"], FIELD)
        self.assertEqual(row["returned"], "copy_of_original_stack")
        self.assertEqual(row["destination"], "same_input_slot")
        self.assertEqual(row["nonmatching"], "empty_remainder")
        self.assertEqual(row["status"], "source_only")
        self.assertEqual(row["matcher_status"], "not_inferred")

    def test_erased_dispatch_must_forward_to_the_same_typed_callback(self):
        for case in ("missing", "different"):
            methods = tables()
            key = (OWNER, METHOD, BRIDGE)
            if case == "missing":
                del methods[key]
            else:
                methods[key][4] = ("INVOKEVIRTUAL", OWNER, "differentRemainder", TYPED)
            self.assertIsNone(retained_tag_field(OWNER, methods, PUBLIC))

    def test_private_or_missing_declaration_cannot_claim_public_recipe_dispatch(self):
        for descriptor in (BRIDGE, TYPED):
            with self.subTest(descriptor=descriptor):
                other_public = {k: v for k, v in PUBLIC.items() if k[2] != descriptor}
                self.assertIsNone(retained_tag_field(OWNER, tables(), other_public))
                # Auxiliary bytecode facts do not imply this method is public.
                unrelated = {**other_public, (OWNER, METHOD, descriptor): [("LITERAL", "1", TAG)]}
                self.assertIsNone(retained_tag_field(OWNER, tables(), unrelated))

    def test_no_guessing_past_changed_branch_slot_or_payload(self):
        for at, op in (
            (11, ("IF_ICMPGE", "26")),
            (19, ("IFNE", "25")),
            (19, ("IFEQ", "24")),
            (21, ("INT", "0")),
            (22, ("LOAD", "1")),
            (23, ("INVOKEVIRTUAL", STACK, "getCraftingRemainder", f"()L{STACK};")),
            (27, ("GOTO", "8")),
            (17, ("GETSTATIC", "fixture/IngredientTags", "REUSABLE", "Lfixture/Ingredient;")),
        ):
            with self.subTest(operation=at, replacement=op):
                methods = tables()
                methods[(OWNER, METHOD, TYPED)][at] = op
                self.assertIsNone(retained_tag_field(OWNER, methods, PUBLIC))

    def test_avoid_shadowed_classes_and_replaced_minecraft_stack_semantics(self):
        hashes = {("class", OWNER + ".class"): "source-sha"}
        for shadow in (OWNER, FIELD[0], STACK, INPUT, LIST):
            self.assertIsNone(review(OWNER, tables(), PUBLIC, hashes, {shadow}))
        self.assertIsNone(review(OWNER, tables(), PUBLIC, hashes | {("class", STACK + ".class"): "replacement"}, set()))
        self.assertIsNone(review(OWNER, tables(), PUBLIC, {}, set()))

    def test_fingerprint_tracks_remainder_separately_from_existing_binding(self):
        basic = dict(sha256="release", factories=[])
        factory = {"id": "fixture:demo", "constructor": (OWNER, "<init>")}
        def summary(row):
            return summarize(dict(basic, crafting_serializer_factories=[row]))
        initial = summary(factory)
        fixed = summary(factory | {"retained_remainder": {"tag_field": FIELD}})
        changed = summary(factory | {"retained_remainder": {"tag_field": ("fixture/Other", *FIELD[1:])}})
        self.assertEqual(initial["retained_crafting_remainders"], 0)
        self.assertEqual(fixed["retained_crafting_remainders"], 1)
        self.assertEqual(initial["crafting_serializer_sha256"], fixed["crafting_serializer_sha256"])
        self.assertNotEqual(initial["retained_crafting_sha256"], fixed["retained_crafting_sha256"])
        self.assertNotEqual(fixed["retained_crafting_sha256"], changed["retained_crafting_sha256"])
