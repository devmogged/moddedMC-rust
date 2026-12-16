"""A reviewed fluid family must agree across bytecode, tags and both mixer directions."""

import json
import unittest
from types import SimpleNamespace

import port_fluids as fluids


class FluidFactory(unittest.TestCase):
    def test_rejects_conditional_or_unknown_properties(self):
        owner = ("demo/Dyes", "make", f"(I)L{fluids.ENTRY};")
        key = f"{owner[0]}#{owner[1]}{owner[2]}"
        setter = ("demo/Dyes", "properties", "(Ldemo/Props;)V")
        code = [("STRING", "fluid/still"), ("STRING", "fluid/flow"),
                ("INVOKEVIRTUAL", "demo/Registrate", "fluid", f"()L{fluids.BUILDER};"),
                ("LAMBDA", "accept", "consumer", "STATIC", *setter),
                *(("INVOKEVIRTUAL", fluids.BUILDER, step, "()V")
                  for step in ("fluidProperties", "source", "block", "bucket")),
                ("INVOKEVIRTUAL", fluids.BUILDER, "register", f"()L{fluids.ENTRY};"), ("ARETURN",)]
        ops = [("STATIC",), ("LOAD", "0"), ("FLOAT", "100.0"),
               ("INVOKEVIRTUAL", "demo/Props", "blastResistance", "(F)Ldemo/Props;"), ("POP",), ("RETURN",)]
        methods = {owner: code, setter: ops}
        self.assertEqual(fluids.factories(methods)[key]["resistance"], 100.0)
        for changed in (code[:2] + [("IFNE",)] + code[2:], code[1:], code[:-3] + code[-2:]):
            self.assertIn("review", fluids.factories({owner: changed, setter: ops})[key])
        self.assertEqual(fluids.factories({owner: code[:2] + code[3:]}), {})
        ops.insert(-1, ("OTHER",))
        self.assertIn("review", fluids.factories(methods)[key])


class ReviewedFamily(unittest.TestCase):
    def setUp(self):
        self.factory = {"demo/Dyes#make": dict(textures=["still", "flow"], resistance=100.0)}
        self.rules = dict(factory="demo/Dyes#make", helpers=["demo/Helper"], source="demo:{variant}_ink",
                          fluids="c:inks", buckets="c:buckets/ink",
                          mixing=dict(bucket=81000, solvent="minecraft:water", enabled_conditions=[{"feature": "inks"}]))
        hashes = {("class", f"demo/{name}.class"): name for name in ("Dyes", "Helper")}
        self.release = SimpleNamespace(data={}, hashes=hashes, issues={})
        self.reg = SimpleNamespace(labels={"demo": {"item.demo.red_ink_bucket": "Red Ink"}},
                                   models={"demo:red_ink_bucket"})
        for group, kind, members in [
            ("inks", "fluid", ["demo:red_ink", "demo:flowing_red_ink"]),
            ("buckets/ink", "item", ["demo:red_ink_bucket"]),
        ]:
            self.put(f"c/tags/{kind}/{group}", dict(values=[
                f"#c:{group}/red", dict(id=f"#c:{group}/extra", required=False)]))
            self.put(f"c/tags/{kind}/{group}/red", dict(values=members))
        self.put("demo/tags/item/powder", dict(values=[dict(id="demo:powder", required=False)]))
        self.forward = {"ingredients": [{"tag": "demo:powder"}, {"fluid": "minecraft:water", "amount": 20250}],
                        "results": [{"fluid": "demo:red_ink", "amount": 20250, "nbt": {}}]}
        self.inverse = {"ingredients": [{"fluid": "demo:red_ink", "amount": 20250}],
                        "results": [{"item": "demo:powder"}], "heatRequirement": "heated"}
        for direction, value in [("item", self.forward), ("fluid", self.inverse)]:
            value.update({"type": "create:mixing", "fabric:load_conditions": [{"feature": "inks"}]})
            self.put(f"demo/recipe/mixing/red_ink_from_{direction}", value)

    def put(self, name, value):
        self.release.data[f"{name}.json"] = (value, b"")

    def select(self):
        return fluids.select_family(self.release, self.reg, self.factory, self.rules)

    def test_reversible_droplets_and_update_guard(self):
        chosen = self.select()
        self.assertEqual(chosen["skipped"], ["extra"])
        self.assertIn(b'"demo:red_ink_bucket", "Red Ink"', fluids.module(chosen))
        forward = json.loads(chosen["resources"]["resources/data/demo/recipe/mixing/red_ink_from_item.json"])
        self.assertNotIn("fabric:load_conditions", forward)
        self.assertEqual(forward["ingredients"][1]["amount"], 250)
        self.assertEqual(forward["results"], [{"id": "demo:red_ink", "amount": 250}])
        scenario = fluids.scenario(chosen, "demo")
        self.assertEqual(scenario.count(b"create:mechanical_mixer"), 2)
        self.assertIn(b"create:blaze_burner", scenario)
        self.release.hashes["class", "demo/Helper.class"] = "changed"
        with self.assertRaisesRegex(ValueError, "helper bytecode"):
            fluids.check_update(chosen, self.select())

    def test_refuse_lossy_or_unbalanced_mix(self):
        self.forward["results"][0]["amount"] = 20251
        with self.assertRaisesRegex(ValueError, "exact"):
            self.select()
        self.forward["results"][0]["amount"] = 40500
        with self.assertRaisesRegex(ValueError, "reversible"):
            self.select()

    def test_refuse_conditions_and_membership_drift(self):
        self.inverse["fabric:load_conditions"] = []
        with self.assertRaisesRegex(ValueError, "conditions"):
            self.select()
        self.inverse["fabric:load_conditions"] = [{"feature": "inks"}]
        self.inverse["results"] = [{"item": "demo:other"}]
        with self.assertRaisesRegex(ValueError, "input tag"):
            self.select()
        self.put("c/tags/item/buckets/ink", dict(values=["#c:buckets/ink/red"]))
        with self.assertRaisesRegex(ValueError, "inconsistent"):
            self.select()
