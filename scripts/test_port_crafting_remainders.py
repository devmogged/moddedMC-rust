"""Verify crafting and consumption remainders remain separate properties."""

import unittest

import port_items as items
from port_classfile import constructor

FACTORY = ("demo/Types", "newItem", f"()L{items.ITEM};")
MEAL = ("demo/Food", "MEAL", f"L{items.FOOD};")
FOOD = {"minecraft:food": {"nutrition": 6, "saturation": 4.0}}
VALUES = {MEAL: (FOOD, False)}


def call(name="craftRemainder", target="STICK", owner=items.ITEM + "s"):
    return [("GETSTATIC", owner, target, f"L{items.ITEM};"),
            ("INVOKEVIRTUAL", items.PROPS, name, f"(L{items.ITEM};)L{items.PROPS};")]


def factory(owner, expressions):
    code = [("NEW", owner), ("DUP",), *expressions,
            ("INVOKESPECIAL", owner, "<init>", f"(L{items.PROPS};)V"), ("ARETURN",)]
    return items.item_components(FACTORY, [], {FACTORY: code}, VALUES)


class CraftRemainderTest(unittest.TestCase):
    def test_plain_food_does_not_inherit_an_eating_remainder(self):
        food = [("GETSTATIC", *MEAL),
                ("INVOKEVIRTUAL", items.PROPS, "food", f"(L{items.FOOD};)L{items.PROPS};")]
        settings = [*constructor(items.PROPS), *food, *call()]
        components, meat, remainder = factory(items.ITEM, settings)
        self.assertEqual(components, FOOD)
        self.assertFalse(meat)
        self.assertEqual(remainder, "minecraft:stick")

        components, _, remainder = factory(items.CONSUMABLE, settings)
        self.assertEqual(components["minecraft:use_remainder"], {"id": "minecraft:stick", "count": 1})
        self.assertEqual(remainder, "minecraft:stick")

    def test_plain_nonfood_preserves_its_named_bottle(self):
        settings = [*constructor(items.PROPS), *call(target="GLASS_BOTTLE")]
        self.assertEqual(factory(items.ITEM, settings), ({}, False, "minecraft:glass_bottle"))

    def test_legacy_property_readers_keep_their_contract(self):
        plain = constructor(items.PROPS)
        self.assertEqual(items.properties(plain, {}, {}), ({}, False))
        with self.assertRaisesRegex(ValueError, "review crafting remainder"):
            items.properties(plain + call(target="BUCKET"), {}, {})

    def test_duplicate_unmapped_and_foreign_returns_are_not_guessed(self):
        for expressions in (call() + call(target="BUCKET"),
                            call(target="f_42590_", name="m_41495_"),
                            call(owner="demo/ForeignItems"), call(target="UNKNOWN")):
            with self.subTest(expressions=expressions), self.assertRaises(ValueError):
                factory(items.ITEM, [*constructor(items.PROPS), *expressions])
        with self.assertRaisesRegex(ValueError, "custom factory"):
            factory("demo/ConditionalVial", [*constructor(items.PROPS), *call(target="GLASS_BOTTLE")])
