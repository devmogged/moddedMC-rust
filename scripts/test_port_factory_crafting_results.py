"""The copied-stack result is evidence, never a supported native recipe."""

import unittest

from port_factory_crafting_results import (
    BLOCK, COMPOUND, COMPONENTS, CUSTOM, DATA, ERASED, INPUT, METHOD, PROVIDER, RECIPE,
    STACK, TYPE, TYPED, TYPED_ARGS, WRITER, result_sites, review,
)
from port_factory_holdout import summarize
from port_jar import reason

O = "sample/recipes/Merge"
C = O + "$Resolved"
W = "sample/Meta"
TYPED_KEY, ERASED_KEY = (O, METHOD, TYPED), (O, METHOD, ERASED)
HELPER = (O, "resolve", f"{TYPED_ARGS}L{C};")
ENCODER = (W, "merge", WRITER)
ERASED_CODE = [
    ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("CHECKCAST", INPUT), ("LOAD", "2"),
    ("INVOKEVIRTUAL", *TYPED_KEY), ("ARETURN",),
]


def table(source):
    return [tuple(line.split()) for line in source.strip().splitlines()]


BODY = table(f"""
INSTANCE
LOAD 0
LOAD 1
LOAD 2
INVOKEVIRTUAL {' '.join(HELPER)}
STORE 3
LOAD 3
IFNONNULL 9
GETSTATIC {STACK} EMPTY L{STACK};
ARETURN
LOAD 3
GETFIELD {C} original L{STACK};
INVOKEVIRTUAL {STACK} copy ()L{STACK};
STORE 4
LOAD 4
GETSTATIC {COMPONENTS} BLOCK_ENTITY_DATA L{TYPE};
INVOKEVIRTUAL {STACK} get (L{TYPE};)Ljava/lang/Object;
CHECKCAST {CUSTOM}
STORE 5
LOAD 5
IFNULL 35
LOAD 3
GETFIELD {C} metadata L{W};
LOAD 2
LOAD 5
INVOKEVIRTUAL {CUSTOM} copyTag ()L{COMPOUND};
INVOKEVIRTUAL {' '.join(ENCODER)}
INVOKESTATIC {CUSTOM} of (L{COMPOUND};)L{CUSTOM};
STORE 6
LOAD 4
GETSTATIC {COMPONENTS} BLOCK_ENTITY_DATA L{TYPE};
LOAD 6
INVOKEVIRTUAL {STACK} set (L{TYPE};Ljava/lang/Object;)Ljava/lang/Object;
POP
LOAD 4
ARETURN
LOAD 4
GETSTATIC {COMPONENTS} CUSTOM_DATA L{TYPE};
GETSTATIC {CUSTOM} EMPTY L{CUSTOM};
INVOKEVIRTUAL {STACK} getOrDefault (L{TYPE};Ljava/lang/Object;)Ljava/lang/Object;
CHECKCAST {CUSTOM}
STORE 6
LOAD 3
GETFIELD {C} metadata L{W};
LOAD 2
LOAD 6
INVOKEVIRTUAL {CUSTOM} copyTag ()L{COMPOUND};
INVOKEVIRTUAL {' '.join(ENCODER)}
INVOKESTATIC {CUSTOM} of (L{COMPOUND};)L{CUSTOM};
STORE 7
LOAD 4
GETSTATIC {COMPONENTS} CUSTOM_DATA L{TYPE};
LOAD 7
INVOKEVIRTUAL {STACK} set (L{TYPE};Ljava/lang/Object;)Ljava/lang/Object;
POP
LOAD 4
ARETURN
""")
TABLES = {
    (O, "<type>", RECIPE): [], (C, "<type>", "java/lang/Object"): [],
    TYPED_KEY: BODY, ERASED_KEY: ERASED_CODE,
    HELPER: [("INSTANCE",), ("ACONST_NULL",), ("ARETURN",)],
    ENCODER: [("INSTANCE",), ("LOAD", "2"), ("ARETURN",)],
}
SITES = dict.fromkeys((TYPED_KEY, ERASED_KEY, ENCODER), [("PUBLIC",)])
HASHES = {("class", owner + ".class"): c * 64 for owner, c in zip((O, C, W), "abc")}


class CraftingResultTests(unittest.TestCase):
    def identify(self, tables=TABLES, sites=SITES, hashes=HASHES, shadows=()):
        return review(O, result_sites(O, tables, sites), tables, sites, hashes, set(shadows))

    def test_copy_components_and_receipts(self):
        result = self.identify()
        self.assertEqual(result["callback"], TYPED_KEY)
        self.assertEqual(result["helper_call"], HELPER)
        self.assertEqual(result["encoder_call"], ENCODER)
        self.assertEqual(result["context_stack_field"], (C, "original", f"L{STACK};"))
        self.assertEqual(result["writes"], {"if_present": "minecraft:block_entity_data", "otherwise": "minecraft:custom_data"})
        self.assertEqual(result["class_sources"], {path: digest for (_, path), digest in HASHES.items()})
        self.assertEqual(result["result"], "copy_of_context_stack")
        self.assertEqual(result["absent_context"], "empty_result")
        self.assertEqual(result["status"], "source_only")
        self.assertEqual(result["matcher_status"], "not_inferred")
        self.assertEqual(result["encoder_payload"], "not_inferred")

    def test_nonpublic_or_absent_declared_methods_do_not_bind(self):
        for private in (TYPED_KEY, ERASED_KEY, ENCODER):
            with self.subTest(private=private):
                self.assertIsNone(self.identify(sites={**SITES, private: []}))
        for declaration in ([("STATIC",), ("ARETURN",)], [("?",)]):
            with self.subTest(helper_declaration=declaration):
                self.assertIsNone(self.identify(tables={**TABLES, HELPER: declaration}))
        for missing in (HELPER, ENCODER, (O, "<type>", RECIPE), (C, "<type>", "java/lang/Object")):
            with self.subTest(missing=missing):
                self.assertIsNone(self.identify(tables={k: v for k, v in TABLES.items() if k != missing}))

    def test_rejects_wrong_forward_descriptor_or_argument(self):
        for index, replacement in ((4, ("LOAD", "1")), (5, ("INVOKEVIRTUAL", *ERASED_KEY))):
            with self.subTest(index=index):
                body = list(ERASED_CODE)
                body[index] = replacement
                self.assertIsNone(self.identify(tables={**TABLES, ERASED_KEY: body}))

    def test_rejects_miswired_payload_branch_or_receiver(self):
        for index, replacement in (
            (7, ("IFNONNULL", "8")), (20, ("IFNULL", "36")), (31, ("LOAD", "7")),
            (29, ("LOAD", "3")), (50, ("LOAD", "3")), (55, ("LOAD", "6")),
            (46, ("INVOKEVIRTUAL", CUSTOM, "getUnsafe", f"()L{COMPOUND};")),
            (47, ("INVOKEVIRTUAL", W, "otherMerge", WRITER)), (30, DATA), (51, BLOCK),
            (43, ("GETFIELD", C, "otherMetadata", f"L{W};")),
        ):
            with self.subTest(index=index):
                body = list(BODY)
                body[index] = replacement
                self.assertIsNone(self.identify(tables={**TABLES, TYPED_KEY: body}))

    def test_rejects_incomplete_canonical_and_versioned_frames(self):
        for owner in (C, W, O):
            with self.subTest(owner=owner):
                self.assertIsNone(self.identify(hashes={k: v for k, v in HASHES.items() if k[1] != owner + ".class"}))
        for shadow in (O, C, W, STACK, INPUT, COMPONENTS, RECIPE):
            with self.subTest(shadow=shadow):
                self.assertIsNone(self.identify(shadows={shadow}))
        self.assertIsNone(self.identify(hashes={**HASHES, ("class", STACK + ".class"): "x" * 64}))

    def test_static_results_and_selection_stay_distinct(self):
        static = table(f"""
INSTANCE
NEW {STACK}
DUP
GETSTATIC sample/Items RESULT Lnet/minecraft/world/item/Item;
INT 3
INVOKESPECIAL {STACK} <init> (Lnet/minecraft/world/level/ItemLike;I)V
ARETURN
""")
        self.assertIsNone(self.identify(tables={**TABLES, TYPED_KEY: static}))
        basics = dict(factories=[], sha256="base")
        declaration = {"id": "sample:merge", "constructor": (O, "<init>", "()V")}
        old = summarize(dict(basics, crafting_serializer_factories=[declaration]))
        row = declaration | {"stateful_crafting_result": self.identify()}
        new = summarize(dict(basics, crafting_serializer_factories=[row]))
        self.assertEqual(old["crafting_serializer_sha256"], new["crafting_serializer_sha256"])
        self.assertEqual(old["stateful_crafting_results"], 0)
        self.assertEqual(new["stateful_crafting_results"], 1)
        self.assertEqual(reason("sample/recipe/test.json", {"type": "sample:merge"}, set()),
                         "review recipe type 'sample:merge'")


if __name__ == "__main__":
    unittest.main()
