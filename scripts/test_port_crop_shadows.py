"""A base CropBlock method proof cannot authorize a version-specific crop owner."""

import copy
import json
import unittest
from pathlib import Path
from types import SimpleNamespace

import port_crops as crops
import port_items as items
import port_native
from port_blocks import BlockRegistrations
from port_classfile import IndexedReleaseHashes, MethodRows, constructor


REGISTRY = "sample/Plants"
FIRST = REGISTRY + "$First"
SECOND = REGISTRY + "$Second"


def fixture(versioned):
    loader = items.NEO
    block_registry = (REGISTRY, "BLOCKS", f"L{loader}$Blocks;")
    item_registry = (REGISTRY, "ITEMS", f"L{loader}$Items;")
    init = [
        ("STRING", "sample"), ("INVOKESTATIC", loader, "createBlocks",
                               f"(Ljava/lang/String;)L{loader}$Blocks;"), ("PUTSTATIC", *block_registry),
        ("STRING", "sample"), ("INVOKESTATIC", loader, "createItems",
                               f"(Ljava/lang/String;)L{loader}$Items;"), ("PUTSTATIC", *item_registry),
    ]
    methods = MethodRows({(REGISTRY, "<clinit>", "()V"): init})
    hashes = IndexedReleaseHashes({("class", owner + ".class"): owner for owner in (REGISTRY, FIRST, SECOND)})
    reg = BlockRegistrations()
    reg.labels["sample"] = {}
    data = {}
    for owner, suffix in ((FIRST, "first"), (SECOND, "second")):
        block_name = suffix + "_crop"
        seed_name = suffix + "_seed"
        block = (REGISTRY, block_name.upper(), crops.SUPPLIER)
        seed = (REGISTRY, seed_name.upper(), crops.SUPPLIER)
        block_factory = (REGISTRY, "make_" + block_name, f"()L{crops.BLOCK};")
        seed_factory = (REGISTRY, "make_" + seed_name, f"()L{items.ITEM};")
        for field, name, factory, registry in (
            (block, block_name, block_factory, block_registry),
            (seed, seed_name, seed_factory, item_registry),
        ):
            init.extend([
                ("GETSTATIC", *registry), ("STRING", name), ("SUPPLIER", *factory),
                ("INVOKEVIRTUAL", registry[2][1:-1], "register",
                 f"(Ljava/lang/String;{crops.SUPPLIER}){crops.SUPPLIER}"),
                ("PUTSTATIC", *field),
            ])
            methods[REGISTRY, "<constant>", field[1]] = []
        methods[block_factory] = [
            ("NEW", owner), ("DUP",), ("GETSTATIC", crops.BASE + "Blocks", "WHEAT", f"L{crops.BLOCK};"),
            ("INVOKESTATIC", crops.SETTINGS, "ofFullCopy", f"(L{crops.BEHAVIOUR};)L{crops.SETTINGS};"),
            ("INVOKESPECIAL", owner, "<init>", crops.CTOR), ("ARETURN",),
        ]
        methods[seed_factory] = [
            ("NEW", crops.SEED), ("DUP",), ("GETSTATIC", *block), crops.GET, ("CHECKCAST",),
            *constructor(items.PROPS), ("INVOKESPECIAL", crops.SEED, "<init>", f"(L{crops.BLOCK};L{items.PROPS};)V"),
            ("ARETURN",),
        ]
        methods[owner, "<crop>", "direct"] = []
        methods[owner, "<init>", crops.CTOR] = [
            ("ALOAD_0",), ("ALOAD_1",), ("INVOKESPECIAL", crops.CROP, "<init>", crops.CTOR), ("RETURN",),
        ]
        methods[owner, "getBaseSeedId", f"()L{crops.ITEM_LIKE};"] = [
            ("GETSTATIC", *seed), crops.GET, ("CHECKCAST", crops.ITEM_LIKE), ("ARETURN",),
        ]
        key = "sample:" + block_name
        seed_key = "sample:" + seed_name
        reg.labels["sample"]["item.sample." + seed_name] = suffix + " Seed"
        reg.models.add(seed_key)
        model = "sample:block/" + block_name
        reg.block_models.add(model)
        reg.states[key] = json.dumps(
            {"variants": {f"age={age}": {"model": model} for age in range(8)}}).encode()
        plain = dict(type="minecraft:item", name=seed_key)
        mature = dict(condition="minecraft:block_state_property", block=key, properties={"age": "7"})
        fortune = dict(function="minecraft:apply_bonus", enchantment="minecraft:fortune",
                       formula="minecraft:binomial_with_bonus_count", parameters=dict(extra=3, probability=0.5714286))
        table = dict(type="minecraft:block", functions=[dict(function="minecraft:explosion_decay")],
                     pools=[dict(rolls=1, entries=[plain]),
                            dict(rolls=1, conditions=[mature], entries=[dict(plain, functions=[fortune])])])
        data[crops.loot_path(key)] = table, json.dumps(table).encode()
    init.append(("RETURN",))
    for shadow in versioned:
        hashes["class", shadow] = "override"
    return reg, methods, SimpleNamespace(hashes=hashes, data=data, issues={})


def attach(*versioned):
    reg, methods, release = fixture(versioned)
    result = {"items": ({}, {"sample:first_seed": "custom seed", "sample:second_seed": "custom seed"}),
              "blocks": ({}, {"sample:first_crop": "custom block", "sample:second_crop": "custom block"})}
    original = copy.deepcopy(dict(methods))
    crops.attach(reg, methods, release, result)
    return result, release, methods, original


class CropShadowTests(unittest.TestCase):
    def test_only_selected_crop_behavior_owner_refuses_native_output(self):
        normal, release, methods, original = attach()
        self.assertEqual(methods, original)
        ready, skipped = normal["crops"]
        self.assertEqual(set(ready), {"sample:first_crop", "sample:second_crop"})
        self.assertFalse(skipped)
        self.assertEqual(set(normal["items"][0]), {"sample:first_seed", "sample:second_seed"})
        self.assertEqual(normal["items"][1], {})
        self.assertEqual(normal["blocks"][1], {})
        self.assertEqual(ready["sample:first_crop"]["drops"], {"sample:first_seed": [2, 5]})
        root = Path("synthetic")
        generated = crops.outputs(root, release, ready, normal["items"][0])
        self.assertIn(b'Crop { id: "sample:first_crop"', generated[root / crops.OUTPUT])
        self.assertIn(b'("age=7", "sample:block/first_crop", 16.0)', generated[root / crops.OUTPUT])

        for shadow in ("META-INF/versions/21/other/First.class",
                       "META-INF/versions/non_numeric/sample/Plants$First.class"):
            with self.subTest(shadow=shadow):
                result, other_release, methods, original = attach(shadow)
                self.assertEqual(methods, original)
                self.assertEqual(result, normal)
                self.assertEqual(crops.outputs(root, other_release, result["crops"][0], result["items"][0]),
                                 generated)

        result, shadowed_release, methods, original = attach("META-INF/versions/21/sample/Plants$First.class")
        self.assertEqual(methods, original)
        admitted, review = result["crops"]
        self.assertEqual(admitted, {"sample:second_crop": ready["sample:second_crop"]})
        self.assertEqual(review, {"sample:first_crop": "version-specific crop behavior owner"})
        self.assertEqual(result["items"][0], {"sample:second_seed": normal["items"][0]["sample:second_seed"]})
        self.assertEqual(result["items"][1], {"sample:first_seed": "custom seed"})
        self.assertEqual(result["blocks"][1], {})
        output = crops.outputs(root, shadowed_release, admitted, result["items"][0])
        self.assertNotIn(b"sample:first_crop", output[root / crops.OUTPUT])
        self.assertIn(b'sample:second_crop', output[root / crops.OUTPUT])
        self.assertNotIn(root / "resources/data" / crops.loot_path("sample:first_crop"), output)
        self.assertEqual(output[root / "resources/data" / crops.loot_path("sample:second_crop")],
                         generated[root / "resources/data" / crops.loot_path("sample:second_crop")])
        self.assertNotIn("sample:first_crop", "\n".join(crops.steps(admitted)))
        self.assertIn(b"release_crops::register(registry)", port_native.library(False, False, crops=bool(admitted)))

        blocked, _, methods, original = attach("META-INF/versions/21/sample/Plants$First.class",
                                                 "META-INF/versions/21/sample/Plants$Second.class")
        self.assertEqual(methods, original)
        self.assertEqual(blocked["crops"], ({}, {"sample:first_crop": "version-specific crop behavior owner",
                                                "sample:second_crop": "version-specific crop behavior owner"}))
        self.assertEqual(blocked["items"][0], {})
        self.assertEqual(blocked["items"][1],
                         {"sample:first_seed": "custom seed", "sample:second_seed": "custom seed"})
        self.assertEqual(list(crops.steps(blocked["crops"][0])), [])
        self.assertNotIn(b"release_crops", port_native.library(False, False, crops=bool(blocked["crops"][0])))
