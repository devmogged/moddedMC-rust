import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

from port_factory_crafting_serializers import (
    BASE, CHAMELEON, GET, REGISTER, ROOT, SERVICE, factory_constructor, resolve, row_candidates,
)
from port_factories import discover
from port_jar import Release
from port_factory_holdout import summarize
from port_wrappers import NEO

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

    def test_discarded_second_registration_keeps_the_same_key_in_review(self):
        owner = "fixture/RecipeRegistry"
        initializer = (owner, "<clinit>", "()V")
        fn = (owner, "build", f"()L{SERIALIZER};")
        registry = (owner, "RECIPES", f"L{NEO};")
        target = (owner, "RECIPE", "Ljava/util/function/Supplier;")
        holder = f"L{NEO.rsplit('/', 1)[0]}/DeferredHolder;"
        register = [
            ("GETSTATIC", *registry), ("STRING", "example"),
            ("LAMBDA", "get", "()" + target[2], "STATIC", *fn),
            ("INVOKEVIRTUAL", NEO, "register", f"(Ljava/lang/String;{target[2]}){holder}"),
        ]
        create = ("INVOKESTATIC", NEO, "create", f"(Lnet/minecraft/core/Registry;Ljava/lang/String;){registry[2]}")
        tables = {
            initializer: [("STATIC",), ROOT, ("STRING", "fixture"), create,
                          ("PUTSTATIC", *registry), *register, ("PUTSTATIC", *target), ("RETURN",)],
            (owner, "<fields>", "-"): [("STATIC", *registry[1:]), ("STATIC", *target[1:])],
            fn: BODY,
        }
        sites = {fn: [SITE], initializer: [("SAM", "6", "()Ljava/lang/Object;", fn[2])]}
        rows = list(row_candidates(tables, sites, list(discover(tables))))
        self.assertEqual(rows, [("fixture:example", "neoforge", fn, target, TARGET)])
        # Another known key site may have an unresolved supplier and no stored holder.
        replacement = [*register[:2], ("GETSTATIC", owner, "OPAQUE", target[2]), register[3], ("POP",)]
        tables[initializer][-1:-1] = replacement
        self.assertEqual(list(row_candidates(tables, sites, list(discover(tables)))), [])

    def test_foreign_service_cannot_borrow_an_exact_chameleon_registry_anchor(self):
        def factory_tables(owner, service):
            init = (owner, "<clinit>", "()V")
            fn = (owner, "build", "()" + BASE)
            registry = (owner, "RECIPES", f"L{CHAMELEON};")
            entry = REGISTER[2].rpartition(")")[2]
            field = (owner, "RECIPE", entry)
            body = [("STATIC",), service, ROOT, ("STRING", "fixture"),
                    ("INVOKEINTERFACE", service[3][1:-1], "create",
                     f"(Lnet/minecraft/core/Registry;Ljava/lang/String;){registry[2]}"),
                    ("PUTSTATIC", *registry),
                    ("GETSTATIC", *registry), ("STRING", "example"),
                    ("LAMBDA", "get", "()" + GET, "STATIC", *fn),
                    ("INVOKEINTERFACE", *REGISTER), ("PUTSTATIC", *field), ("RETURN",)]
            return ({init: body, fn: BODY,
                     (owner, "<fields>", "-"): [("STATIC", *registry[1:]), ("STATIC", *field[1:])]},
                    {init: [("SAM", "7", "()Ljava/lang/Object;", fn[2])], fn: [SITE]}, fn, field)

        good, sites, supplier, field = factory_tables("fixture/Good", SERVICE)
        foreign, foreign_sites, _, _ = factory_tables(
            "fixture/Foreign", ("GETSTATIC", "fixture/Unknown", "REGISTRY", "Lfixture/RegistryService;"))
        self.assertEqual(list(row_candidates(good, sites, list(discover(good)))),
                         [("fixture:example", "chameleon", supplier, field, TARGET)])
        self.assertEqual(list(row_candidates(foreign, foreign_sites, list(discover(foreign)))), [])
        joint = good | foreign
        self.assertEqual(list(row_candidates(joint, sites | foreign_sites, list(discover(joint)))), [])

    def test_version_shadow_prevents_consulting_the_base_only_reader(self):
        blob = b"RECIPE_SERIALIZER " + NEO.encode()
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / "reference.jar"
            with zipfile.ZipFile(archive, "w") as jar:
                jar.writestr("data/fixture/recipe/demo.json", json.dumps({"type": "fixture:demo"}))
                jar.writestr("fixture/RecipeRegistry.class", blob)
                jar.writestr("META-INF/versions/21/fixture/RecipeRegistry.class", blob)
            with patch("port_factory_crafting_serializers.ClassIndex") as index:
                self.assertEqual(resolve(Release(archive, normalize=False)), [])
                index.assert_not_called()

    def test_holdout_fingerprints_link_meaning_even_when_the_count_is_unchanged(self):
        basics = dict(sha256="release", factories=[])
        record = dict(id="fixture:demo", constructor=TARGET, resources=[dict(path="fixture/recipe/demo.json")])
        a = summarize(dict(basics, crafting_serializer_factories=[record]))
        b = summarize(dict(basics, crafting_serializer_factories=[record | {"constructor": ("foreign/Recipe", *TARGET[1:])}]))
        self.assertEqual(a["crafting_serializer_factories"], 1)
        self.assertEqual(b["crafting_serializer_factories"], 1)
        self.assertNotEqual(a["crafting_serializer_sha256"], b["crafting_serializer_sha256"])
