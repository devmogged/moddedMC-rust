"""The item review binds exact call sites, not arbitrary matching item strings."""

import hashlib
import json
import tomllib
import unittest
import zipfile
from pathlib import Path

import port_factories
import port_item_probe
import port_reviewed_items as reviewed
from port_test_fixture import JavaFixture


def row(name, **changes):
    entry = dict(caller=("demo/Catalog", "<clinit>", "()V"), path=name, opcode="INVOKEINTERFACE",
                 register=("demo/Catalog$Registry", "add", reviewed.SIGNATURE),
                 factory=("demo/Catalog", "create", "()Ldemo/Catalog$Item;"))
    return {**entry, **changes}


def profile():
    return dict(sha256="1" * 64, namespace="sample", package="test-port",
                wrapper=dict(owner="demo/Catalog$Registry", method="add", opcode="INVOKEINTERFACE",
                             item_type="demo/Catalog$Item"),
                catalogs={"demo/Catalog": {"1": ["bucket", "rake"], "16": ["meal"]}},
                damage={"rake": 30}, rarity={"bucket": "rare"}, enchantability={"rake": 3},
                food={"meal": dict(nutrition=4, saturation=2.4)})


def report():
    return dict(sha256="1" * 64, factories=[row("bucket", review="unresolved factory body"),
                                           row("rake"), row("meal")])


class ReviewedItems(unittest.TestCase):
    def test_component_expectations_and_absence_reach_the_existing_probe(self):
        specs = reviewed.expectations(profile(), report())
        fields = {k: port_item_probe.fields(v) for k, v in specs.items()}
        self.assertEqual(fields["sample:bucket"], {"minecraft:max_stack_size": 1, "minecraft:food": None,
                                                   "minecraft:rarity": "rare"})
        self.assertEqual(fields["sample:rake"]["minecraft:max_damage"], 30)
        self.assertEqual(fields["sample:rake"]["minecraft:enchantable"], {"value": 3})
        self.assertEqual(fields["sample:meal"]["minecraft:max_stack_size"], 16)
        self.assertEqual(fields["sample:meal"]["minecraft:food"], {"nutrition": 4, "saturation": 2.4})
        checks, rows = [], []
        port_item_probe.add_item("sample:bucket", fields["sample:bucket"], checks, rows)
        self.assertEqual(json.loads(rows[0].split("\t")[1])[-1], ["minecraft:food", None])
        port_item_probe.apply_results("  ok: port_items 0 RYYV", checks)
        self.assertEqual(checks[-1]["status"], "different value")

    def test_exact_callers_required_no_unlisted_repeated_or_missing_supplier(self):
        for change in [row("new"), row("meal"), row("bucket", caller=("demo/Foreign", "<clinit>", "()V")),
                       row("bucket", register=("demo/Catalog$Other", "add", reviewed.SIGNATURE)),
                       row("bucket", register=("demo/Catalog$Registry", "add", "(Ljava/lang/String;)V")),
                       row("bucket", opcode="INVOKEVIRTUAL"), row("bucket", caller=("demo/Catalog", "late", "()V")),
                       row("bucket", factory=("demo/Catalog", "make", "(I)Ldemo/Catalog$Item;")),
                       row("bucket", factory=("demo/Catalog", "make", "()Ldemo/Block;")),
                       row("bucket", factory=("demo/Other", "make", "()Ldemo/Catalog$Item;")),
                       row("bucket", review="outside an unconditional class initializer")]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                data = report()
                data["factories"][0] = change
                reviewed.expectations(profile(), data)
        for rows in [[], report()["factories"] * 2, report()["factories"] + [row("unexpected")]]:
            with self.assertRaises(ValueError):
                reviewed.expectations(profile(), dict(report(), factories=rows))

    def test_multiple_explicit_callers_with_disjoint_items(self):
        data, policy = report(), profile()
        policy["catalogs"]["demo/Liquids"] = {"16": ["drink"]}
        data["factories"].append(row("drink", caller=("demo/Liquids", "<clinit>", "()V"),
                                     factory=("demo/Liquids", "make", "()Ldemo/Catalog$Item;")))
        self.assertIn("sample:drink", reviewed.expectations(policy, data))
        policy["catalogs"]["demo/Liquids"]["16"].append("bucket")
        with self.assertRaises(ValueError):
            reviewed.expectations(policy, data)

    def test_rejects_bad_release_profile_ids_and_values(self):
        for change in [dict(sha256="0" * 64), dict(package="../test"), dict(namespace="bad\ncmd stop"),
                       dict(unknown=True), dict(wrapper={}), dict(catalogs={}), dict(damage={"meal": 5}),
                       dict(damage={"rake": False}), dict(rarity={"ghost": "common"}),
                       dict(enchantability={"rake": 0}), dict(rarity={"meal": "heroic"}),
                       dict(food={"meal": dict(nutrition=1, saturation=float("nan"))}),
                       dict(food={"meal": dict(nutrition=1, saturation=0, effect=True)})]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                reviewed.expectations(dict(profile(), **change), report())
        for value in [{"65": ["meal"]}, {"01": ["rake"]}, {"1": ["x\ncmd stop"]}, {"1": ["bad/../dir"]}]:
            with self.assertRaises(ValueError):
                reviewed.expectations(dict(profile(), catalogs={"demo/Catalog": value}), report())

    def test_checked_in_review_counts_and_real_defect_target(self):
        fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/saints-dragons-reviewed-items.toml"
        data = tomllib.loads(fixture.read_text(encoding="utf-8"))
        paths = [p for tables in data["catalogs"].values() for group in tables.values() for p in group]
        self.assertEqual((len(paths), len(set(paths))), (109, 109))
        self.assertIn("bucket_of_moop", paths)
        self.assertNotIn("bucket_of_moop", data["food"])
        self.assertIn("raw_moop", data["food"])


class ReviewedJavaSupplier(JavaFixture):
    def test_explicit_forge_constructor_groups_do_not_expand_to_the_whole_registry(self):
        self.compile_fixture({
            "net/minecraft/world/item/Item": "public class Item {}",
            "net/minecraftforge/registries/RegistryObject": "public class RegistryObject<T> {}",
            "net/minecraftforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public RegistryObject<T> register(String name, Supplier<T> s) {
                        throw new AssertionError("must never run");
                    }
                }
            """,
            "demo/Catalog": """
                import net.minecraft.world.item.Item;
                import net.minecraftforge.registries.*;
                public class Catalog {
                    static class Bucket extends Item {}
                    static class Rake extends Item {}
                    static DeferredRegister<Item> r = new DeferredRegister<>();
                    static RegistryObject<Item> a = r.register("bucket", () -> new Bucket());
                    static RegistryObject<Item> b = r.register("rake", () -> new Rake());
                    static RegistryObject<Item> c = r.register("meal", () -> new Item());
                }
            """
        })
        jar = self.root / "forge.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for p in self.root.rglob("*.class"):
                z.write(p, p.relative_to(self.root))
        policy = profile()
        policy["sha256"] = hashlib.sha256(jar.read_bytes()).hexdigest()
        policy["catalogs"] = {"demo/Catalog": {"1": ["bucket", "rake"]}}
        policy["food"] = {}
        groups = {"demo/Catalog$Bucket": ["bucket"], "demo/Catalog$Rake": ["rake"]}
        policy["wrapper"] = dict(reviewed.FORGE_WRAPPER, forge_constructors=groups)
        data, _ = port_factories.scan(jar, digest=policy["sha256"])
        self.assertEqual(len(data["factories"]), 3)
        specs = reviewed.expectations(policy, data)
        self.assertEqual(set(specs), {"sample:bucket", "sample:rake"})
        self.assertIsNone(port_item_probe.fields(specs["sample:bucket"])["minecraft:food"])

        # Do not reinterpret the default supplier-returning schema as Forge.
        for wrapper in [reviewed.FORGE_WRAPPER, dict(policy["wrapper"], opcode="INVOKESTATIC"),
                        dict(policy["wrapper"], owner="demo/Other"), dict(policy["wrapper"], forge_constructors={}),
                        dict(policy["wrapper"], forge_constructors={"demo/Catalog$Bucket": ["bucket"]}),
                        dict(policy["wrapper"], forge_constructors={"demo/Catalog$Bucket": ["bucket", "rake"]}),
                        dict(policy["wrapper"], forge_constructors=dict(groups, extra=["rake"]))]:
            with self.subTest(wrapper=wrapper), self.assertRaises(ValueError):
                reviewed.expectations(dict(policy, wrapper=wrapper), data)

        bucket = next(r for r in data["factories"] if r["path"] == "bucket")
        others = [r for r in data["factories"] if r is not bucket]
        for change in [dict(review="unresolved factory body"), dict(shape="reference"), dict(constructor=None),
                       dict(register=(reviewed.FORGE, "register", reviewed.SIGNATURE)), dict(opcode="INVOKESTATIC")]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                reviewed.expectations(policy, dict(data, factories=others + [dict(bucket, **change)]))
        for other in [dict(bucket, path="unreviewed_bucket"), dict(bucket, constructor="demo/Other"),
                      dict(bucket, path="meal")]:
            with self.subTest(other=other), self.assertRaises(ValueError):
                reviewed.expectations(policy, dict(data, factories=data["factories"] + [other]))

    def test_pinned_supplier_is_read_without_executing_java(self):
        self.compile_fixture({"demo/Catalog": """
            import java.util.function.Supplier;
            public class Catalog {
                interface Registry { Supplier<Item> add(String name, Supplier<Item> creator); }
                static class Item {}
                static Registry registry() { throw new AssertionError("must never run"); }
                static Registry r = registry();
                static Supplier<Item> a = r.add("bucket", () -> new Item());
                static Supplier<Item> b = r.add("rake", () -> new Item());
                static Supplier<Item> c = r.add("meal", () -> new Item());
            }
        """})
        jar = self.root / "fixture.jar"
        with zipfile.ZipFile(jar, "w") as z:
            for p in self.root.rglob("*.class"):
                z.write(p, p.relative_to(self.root))
        policy = profile()
        policy["sha256"] = hashlib.sha256(jar.read_bytes()).hexdigest()
        data, _ = port_factories.scan(jar, digest=policy["sha256"])
        self.assertEqual(len(reviewed.expectations(policy, data)), 3)
        with self.assertRaises(ValueError):
            port_factories.scan(jar, digest="0" * 64)


if __name__ == "__main__":
    unittest.main()
