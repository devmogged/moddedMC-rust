import unittest

from port_factory_crafting_remainders import BRIDGE, INPUT, TYPED, retained_tag_field


class CraftingRemainderProof(unittest.TestCase):
    def test_erased_dispatch_must_forward_to_the_same_typed_callback(self):
        owner = "fixture/CopyRemainderRecipe"
        wrong = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("CHECKCAST", INPUT),
                 ("INVOKEVIRTUAL", owner, "differentRemainder", TYPED), ("ARETURN",)]
        methods = {(owner, "getRemainingItems", BRIDGE): wrong}
        self.assertIsNone(retained_tag_field(owner, methods))
