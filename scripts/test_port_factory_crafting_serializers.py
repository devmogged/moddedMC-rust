import unittest

from port_factory_crafting_serializers import factory_constructor

SERIALIZER = "net/minecraft/world/item/crafting/SimpleCraftingRecipeSerializer"
FACTORY = "L" + SERIALIZER + "$Factory;"
CATEGORY = "Lnet/minecraft/world/item/crafting/CraftingBookCategory;"
RECIPE = "Lnet/minecraft/world/item/crafting/CraftingRecipe;"
OWNER = "fixture/PickedRecipe"
TARGET = (OWNER, "<init>", f"({CATEGORY})V")
BODY = [
    ("STATIC",),
    ("NEW", SERIALIZER),
    ("DUP",),
    ("LAMBDA", "create", "()" + FACTORY, "CONSTRUCTOR", *TARGET),
    ("INVOKESPECIAL", SERIALIZER, "<init>", f"({FACTORY})V"),
    ("ARETURN",),
]
SITE = ("SAM", "2", f"({CATEGORY}){RECIPE}", f"({CATEGORY})L{OWNER};")


class CraftingSerializerFactoryTests(unittest.TestCase):
    def test_exact_constructor_reference(self):
        self.assertEqual(factory_constructor(BODY, [SITE]), TARGET)

    def test_does_not_infer_from_the_allocated_serializer_alone(self):
        self.assertIsNone(factory_constructor(BODY, []))
        self.assertIsNone(factory_constructor(BODY, [("SAM", "3", *SITE[2:])]))
        self.assertIsNone(factory_constructor(
            [*BODY[:3], ("LAMBDA", "create", "()" + FACTORY, "STATIC", OWNER, "custom", "()Lfixture/PickedRecipe;"),
             *BODY[4:]], [SITE]))
