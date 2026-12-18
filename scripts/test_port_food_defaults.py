"""Keep named FoodProperties.Builder defaults explicit, with bounded review."""

import unittest

from port_classfile import constructor
from port_food import BUILDER, EFFECT_INSTANCE, FOOD, food


def call(name, args=""):
    return "INVOKEVIRTUAL", BUILDER, name, f"({args})L{BUILDER};"


def build(name="build"):
    return "INVOKEVIRTUAL", BUILDER, name, f"()L{FOOD};"


class FoodBuilderDefaultsTest(unittest.TestCase):
    def test_effect_only_named_builder_uses_zero_without_losing_the_effect(self):
        supplier = ("fixture/Foods", "effect", f"()L{EFFECT_INSTANCE};")
        holder = "Lnet/minecraft/core/Holder;"
        methods = {supplier: [
            ("NEW", EFFECT_INSTANCE), ("DUP",),
            ("GETSTATIC", "net/minecraft/world/effect/MobEffects", "NIGHT_VISION", holder),
            ("INT", "400"), ("INT", "0"),
            ("INVOKESPECIAL", EFFECT_INSTANCE, "<init>", f"({holder}II)V"), ("ARETURN",),
        ]}
        components, meat = food([
            *constructor(BUILDER), ("SUPPLIER", *supplier), ("FLOAT", "1.0"),
            call("effect", "Ljava/util/function/Supplier;F"), call("alwaysEdible"), build(),
        ], methods)
        self.assertEqual(components["minecraft:food"], {
            "nutrition": 0, "saturation": 0.0, "can_always_eat": True,
        })
        effect = components["minecraft:consumable"]["on_consume_effects"][0]["effects"][0]
        self.assertEqual((effect["id"], effect["duration"], effect["amplifier"]),
                         ("minecraft:night_vision", 400, 0))
        self.assertFalse(meat)

    def test_each_omitted_named_field_is_independent(self):
        for setter, nutrition in [
            ([("INT", "4"), call("nutrition", "I")], 4),
            ([("FLOAT", "0.65"), call("saturationModifier", "F")], 0),
        ]:
            with self.subTest(setter=setter):
                components, _ = food([*constructor(BUILDER), *setter, build()], {})
                self.assertEqual(components["minecraft:food"]["nutrition"], nutrition)
                self.assertEqual(components["minecraft:food"]["saturation"], 0.0)

    def test_legacy_aliases_do_not_inherit_unverified_defaults(self):
        for chain in ([call("m_38765_"), build("m_38767_")],
                      [("INT", "4"), call("m_38760_", "I"), build()]):
            with self.subTest(chain=chain), self.assertRaisesRegex(ValueError, "invalid nutrition"):
                food([*constructor(BUILDER), *chain], {})

    def test_unknown_operations_still_require_review(self):
        with self.assertRaisesRegex(ValueError, "extra properties"):
            food([*constructor(BUILDER), call("opaque"), build()], {})
