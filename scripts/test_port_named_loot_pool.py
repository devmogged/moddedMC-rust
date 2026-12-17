"""A named weighted pool need not be the first pool."""

import unittest

import port_named_loot_pool as pools

OWNER = "example/world/WeightedModule"
METHOD = "loot"
FIELD = "SNIFFER_DIGGING"
ITEM = "Lnet/minecraft/world/level/block/Block;"


def handler(name="main"):
    start = pools.guard_shape(FIELD)
    jump = len(start) + 1 + 24
    return [*start, ("IFEQ", str(jump)),
            *pools.insertion_shape(OWNER, name, "sapling", ITEM, "3", "4", jump), ("RETURN",)]


class NamedPoolTest(unittest.TestCase):
    def test_main_first_matches_reordered_and_missing_differ(self):
        self.assertEqual(pools.project("main", 0, ["main", "bonus"]),
                         dict(named_index=0, native_index=0, verdict="matching_selection_only"))
        self.assertEqual(pools.project("main", 0, ["bonus", "main"]),
                         dict(named_index=1, native_index=0, verdict="different_pool_selection"))
        self.assertEqual(pools.project("main", 0, ["bonus"]),
                         dict(named_index=None, native_index=0, verdict="different_pool_selection"))
        self.assertEqual(pools.project("main", 0, ["main", "main"])["verdict"], "ambiguous_named_pool_review")
        self.assertEqual(pools.project("main", 0, [])["verdict"], "no_pool_selected")

    def test_source_literal_not_position_and_defaults_not_generic_weights(self):
        control = pools.named_insertion(handler(), OWNER, FIELD)
        self.assertEqual((control["selector"], control["weight"], control["quality"], control["missing_pool"]),
                         ("main", "builder_default", "builder_default", "skip"))
        alternate = pools.named_insertion(handler("other"), OWNER, FIELD)
        self.assertEqual(alternate["selector"], "other")
        self.assertEqual(pools.project(alternate["selector"], 0, ["main", "other"])["named_index"], 1)
        mutant = handler()
        i = next(i for i, op in enumerate(mutant) if op[0] == "IFNULL")
        mutant[i] = ("IFNONNULL", mutant[i][1])
        with self.assertRaisesRegex(ValueError, "must null-check"):
            pools.named_insertion(mutant, OWNER, FIELD)
        mutant = handler()
        i = next(i for i, op in enumerate(mutant) if len(op) == 4 and op[2] == "build")
        mutant[i] = ("INVOKEVIRTUAL", pools.BUILDER, "setWeight", f"(I)L{pools.BUILDER};")
        with self.assertRaisesRegex(ValueError, "default builder entry"):
            pools.named_insertion(mutant, OWNER, FIELD)

    def test_module_with_no_exact_subscriber_does_not_gain_evidence(self):
        annotation = {"@": pools.MODULE, "category": "world"}
        subscriber = {"method": METHOD + pools.EVENT_SIG, "annotations": [{"@": pools.PLAY}]}
        info = {"owner": OWNER, "annotations": [annotation], "methods": [subscriber]}
        entry = pools.lifecycle(info, OWNER, METHOD, "world")
        self.assertEqual(entry["state"], "declared_lifecycle_only")
        subscriber["annotations"] = []
        with self.assertRaisesRegex(ValueError, "PlayEvent subscriber"):
            pools.lifecycle(info, OWNER, METHOD, "world")

    def test_declared_settings_do_not_establish_handler_operands(self):
        init = [("INT", "1"), ("PUTSTATIC", OWNER, "rawWeight", "I"), ("RETURN",)]
        declarations = {"rawWeight:I": {"@": pools.CONFIG}}
        self.assertEqual(pools.unused_defaults(handler(), init, declarations, OWNER, ["rawWeight"]), {"rawWeight": 1})
        reads = [("GETSTATIC", OWNER, "rawWeight", "I"), *handler()]
        with self.assertRaisesRegex(ValueError, "consumed by the handler"):
            pools.unused_defaults(reads, init, declarations, OWNER, ["rawWeight"])


if __name__ == "__main__":
    unittest.main()
