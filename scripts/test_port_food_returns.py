"""Verify that an explicit named food conversion is not a crafting return."""

import unittest

from port_classfile import constructor
from port_food import BUILDER, EFFECT_INSTANCE, FOOD, food
from port_items import BOWL, CONSUMABLE, ITEM, PROPS, item_components


def builder_call(name, args=""):
    return "INVOKEVIRTUAL", BUILDER, name, f"({args})L{BUILDER};"


def vanilla_ref(field, *, owner=ITEM + "s"):
    return "GETSTATIC", owner, field, f"L{ITEM};"


CONVERT = builder_call("usingConvertsTo", "Lnet/minecraft/world/level/ItemLike;")
FOOD_PREFIX = [
    *constructor(BUILDER), ("INT", "7"), builder_call("nutrition", "I"),
    ("FLOAT", "0.75"), builder_call("saturationModifier", "F"),
]
BUILD = ("INVOKEVIRTUAL", BUILDER, "build", f"()L{FOOD};")
FACTORY = ("example/Registry", "food", f"()L{ITEM};")


def factory(owner, crafting=False, replace_food=False):
    code = [
        ("NEW", owner), ("DUP",), *constructor(PROPS), *FOOD_PREFIX,
        vanilla_ref("BOWL"), CONVERT, BUILD,
        ("INVOKEVIRTUAL", PROPS, "food", f"(L{FOOD};)L{PROPS};"),
    ]
    if crafting:
        code += [vanilla_ref("STICK"), ("INVOKEVIRTUAL", PROPS, "craftRemainder", f"(L{ITEM};)L{PROPS};")]
    if replace_food:
        code += [*FOOD_PREFIX, BUILD, ("INVOKEVIRTUAL", PROPS, "food", f"(L{FOOD};)L{PROPS};")]
    code += [("INVOKESPECIAL", owner, "<init>", f"(L{PROPS};)V"), ("ARETURN",)]
    return item_components(FACTORY, [], {FACTORY: code}, {})


class FoodReturnTest(unittest.TestCase):
    def test_named_conversion_does_not_assign_a_crafting_remainder(self):
        components, meat, crafting = factory(ITEM)
        self.assertEqual(components["minecraft:use_remainder"], {"id": "minecraft:bowl", "count": 1})
        self.assertEqual(components["minecraft:food"]["nutrition"], 7)
        self.assertIsNone(crafting)
        self.assertFalse(meat)

    def test_independent_explicit_conversion_and_crafting_remainders(self):
        components, _, crafting = factory(ITEM, crafting=True)
        self.assertEqual(components["minecraft:use_remainder"], {"id": "minecraft:bowl", "count": 1})
        self.assertEqual(crafting, "minecraft:stick")

    def test_replacing_the_food_profile_drops_the_old_use_conversion_only(self):
        components, _, crafting = factory(ITEM, crafting=True, replace_food=True)
        self.assertNotIn("minecraft:use_remainder", components)
        self.assertEqual(crafting, "minecraft:stick")

    def test_conversion_is_not_assumed_on_overriding_food_classes(self):
        for owner in (BOWL, CONSUMABLE):
            with self.subTest(owner=owner), self.assertRaisesRegex(ValueError, "food conversion on custom"):
                factory(owner)

    def test_ambiguous_or_unknown_targets_remain_unresolved(self):
        for calls in (
            [vanilla_ref("BOWL", owner="example/Items"), CONVERT],
            [vanilla_ref("NOT_A_VANILLA_ITEM"), CONVERT],
            [vanilla_ref("BOWL"), CONVERT, vanilla_ref("GLASS_BOTTLE"), CONVERT],
        ):
            with self.subTest(calls=calls), self.assertRaises(ValueError):
                food([*FOOD_PREFIX, *calls, BUILD], {})


class FoodEffectForwardingTest(unittest.TestCase):
    owner = "example/FoodValues"
    supplier = (owner, "lambda$static$0", f"()L{EFFECT_INSTANCE};")
    helper = (owner, "effectWithDuration", f"(I)L{EFFECT_INSTANCE};")
    holder = ("example/Effects", "NOURISHING", "Lnet/minecraft/core/Holder;")
    code = [*FOOD_PREFIX, ("SUPPLIER", *supplier), ("FLOAT", "1.0"),
            builder_call("effect", "Ljava/util/function/Supplier;F"), vanilla_ref("BOWL"), CONVERT, BUILD]
    supplier_body = [("INT", "6000"), ("INVOKESTATIC", *helper), ("ARETURN",)]
    helper_body = [("NEW", EFFECT_INSTANCE), ("DUP",), ("GETSTATIC", *holder),
                   ("ILOAD_0",), ("INT", "0"), ("INT", "0"), ("INT", "0"),
                   ("INVOKESPECIAL", EFFECT_INSTANCE, "<init>", f"({holder[2]}IIZZ)V"), ("ARETURN",)]

    def test_literal_call_reaches_the_existing_constructor_and_holder_checks(self):
        methods = {self.supplier: self.supplier_body, self.helper: self.helper_body}
        components, _ = food(self.code, methods, {self.holder: "example:nourishing"})
        effect, = components["minecraft:consumable"]["on_consume_effects"]
        self.assertEqual(effect["probability"], 1.0)
        self.assertEqual(effect["effects"], [{"id": "example:nourishing", "duration": 6000,
                                              "amplifier": 0, "ambient": False,
                                              "show_particles": False, "show_icon": False}])
        self.assertEqual(components["minecraft:use_remainder"]["id"], "minecraft:bowl")
        with self.assertRaises(ValueError):
            food(self.code, methods)

    def test_dynamic_argument_opaque_body_invalid_slot_and_recursion_stay_reviewable(self):
        for supplier, helper in (
            ([("GETSTATIC", "example/Values", "DURATION", "I"), *self.supplier_body[1:]], self.helper_body),
            (self.supplier_body, [("INVOKESTATIC", "example/Config", "reload", "()V"), *self.helper_body]),
            (self.supplier_body, [*self.helper_body[:3], ("ILOAD_1",), *self.helper_body[4:]]),
            (self.supplier_body, [("ILOAD_0",), ("INVOKESTATIC", *self.helper), ("ARETURN",)]),
        ):
            with self.subTest(supplier=supplier, helper=helper), self.assertRaises(ValueError):
                food(self.code, {self.supplier: supplier, self.helper: helper},
                     {self.holder: "example:nourishing"})
