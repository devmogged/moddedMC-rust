"""Keep provider-proven subclass behavior separate from opaque item factories."""

import unittest
from types import SimpleNamespace

import port_effects
import port_food
import port_item_profiles as profile
import port_items
from port_classfile import constructor

OWNER = "example/library/CustomDrink"
DESC = f"(L{profile.PROPS};Z)V"
HASHES = {
    ("class", profile.CONSUMABLE + ".class"): profile.REVIEWED_PARENT,
    ("class", OWNER + ".class"): "fixture",
}


def rows():
    return {
        (OWNER, "<type>", profile.CONSUMABLE): [],
        (OWNER, "<fields>", "-"): [],
        (OWNER, "<init>", DESC): [("INSTANCE",), profile.load(0), profile.load(1), profile.load(2),
                                   ("INVOKESPECIAL", profile.CONSUMABLE, "<init>", DESC), ("RETURN",)],
        (OWNER, *profile.ANIMATION): [
            ("INSTANCE",), ("GETSTATIC", profile.USE_ANIM, "DRINK", f"L{profile.USE_ANIM};"), ("ARETURN",)],
        (OWNER, *profile.DURATION): [("INSTANCE",), ("INT", "36"), ("IRETURN",)],
        (OWNER, *profile.USE): list(profile.DRINK_GUARD),
    }


class DrinkProfileTest(unittest.TestCase):
    def test_named_health_boost_does_not_admit_a_custom_effect_holder(self):
        new = [("NEW", port_food.EFFECT_INSTANCE), ("DUP",)]
        holder = "Lnet/minecraft/core/Holder;"
        effect = [("INT", "100"), ("INT", "0"),
                  ("INVOKESPECIAL", port_food.EFFECT_INSTANCE, "<init>", f"({holder}II)V")]
        vanilla = ("GETSTATIC", port_food.EFFECT + "s", "HEALTH_BOOST", holder)
        self.assertEqual(port_food.effect_instance([*new, vanilla, *effect])["id"], "minecraft:health_boost")
        with self.assertRaisesRegex(ValueError, "custom food effect"):
            port_food.effect_instance([*new, ("GETSTATIC", "demo/Effects", "HEALTH_BOOST", holder), *effect])

    def test_verified_override_can_describe_a_differently_named_subclass(self):
        self.assertEqual(profile.reviewed(rows(), HASHES),
                         {OWNER: profile.DrinkProfile(frozenset({DESC}), 36)})

    def test_unknown_parent_or_changes_to_use_and_forwarding_stay_in_review(self):
        self.assertEqual(profile.reviewed(rows(), {**HASHES, ("class", profile.CONSUMABLE + ".class"): "changed"}), {})
        for key, index, replacement in [
            ((OWNER, *profile.USE), 14, ("IFEQ", "24")),
            ((OWNER, *profile.DURATION), 1, ("INT", "0")),
            ((OWNER, "<init>", DESC), 3, ("INT", "0")),
        ]:
            case = rows()
            case[key][index] = replacement
            with self.subTest(key=key):
                self.assertEqual(profile.reviewed(case, HASHES), {})
        self.assertEqual(profile.reviewed({**rows(),
                                          (OWNER, "affectConsumer", "()V"): [("INSTANCE",), ("RETURN",)]}, HASHES), {})

    def test_consumer_cannot_shadow_either_supported_class(self):
        providers = port_effects.Providers()
        providers.drinks = profile.reviewed(rows(), HASHES)
        self.assertEqual(port_effects.drink_bindings(providers, SimpleNamespace(hashes={})), providers.drinks)
        for owner in (OWNER, profile.CONSUMABLE):
            with self.subTest(owner=owner):
                shadow = SimpleNamespace(hashes={("class", owner + ".class"): "unverified"})
                self.assertEqual(port_effects.drink_bindings(providers, shadow), {})

    def test_profile_changes_use_not_food_or_crafting_and_requires_trust(self):
        field = ("demo/Foods", "MEAL", f"L{profile.FOOD};")
        props = profile.PROPS
        factory = ("demo/Items", "create", f"()L{profile.ITEM};")
        values = {field: ({"minecraft:food": {"nutrition": 5, "saturation": 7.0},
                           "minecraft:consumable": {"consume_seconds": 0.8, "animation": "eat",
                                                    "has_consume_particles": True}}, False)}
        code = [("NEW", OWNER), ("DUP",), *constructor(props), ("GETSTATIC", *field),
                ("INVOKEVIRTUAL", props, "food", f"(L{profile.FOOD};)L{props};"),
                ("GETSTATIC", profile.ITEM + "s", "GLASS_BOTTLE", f"L{profile.ITEM};"),
                ("INVOKEVIRTUAL", props, "craftRemainder", f"(L{profile.ITEM};)L{props};"),
                ("INT", "1"), ("INVOKESPECIAL", OWNER, "<init>", DESC), ("ARETURN",)]
        with self.assertRaisesRegex(ValueError, "custom factory"):
            port_items.item_components(factory, [], {factory: code}, values)
        components, _, remainder = port_items.item_components(
            factory, [], {factory: code}, values, drinks=profile.reviewed(rows(), HASHES))
        self.assertEqual(remainder, "minecraft:glass_bottle")
        self.assertEqual(components["minecraft:use_remainder"], {"id": remainder, "count": 1})
        self.assertEqual(components["minecraft:food"], values[field][0]["minecraft:food"])
        self.assertEqual(components["minecraft:consumable"], {
            "consume_seconds": 1.8, "animation": "drink", "has_consume_particles": False,
            "sound": "minecraft:entity.generic.drink",
        })
        self.assertEqual(values[field][0]["minecraft:consumable"]["animation"], "eat")
