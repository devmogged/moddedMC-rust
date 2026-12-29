"""A reviewed fluid family must agree across bytecode, tags and both mixer directions."""

import json
import unittest
from types import SimpleNamespace

import port_fluids as fluids
from port_classfile import constructor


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


class NativeRegistrations(unittest.TestCase):

    def test_registered_bucket_operations_compose_and_refuse_wrong_receiver(self):
        props, builder, fluid = fluids.PROPS, fluids.ITEM_BUILDER, fluids.BUILDER
        option = ("demo/Factory", "limit", f"(L{props};)L{props};")
        callback = ("LAMBDA", "apply", f"()L{fluids.OPERATOR};", "STATIC", *option)
        methods = {option: [("STATIC",),("LOAD","0"),("INT","8"),
                            ("INVOKEVIRTUAL",props,"stacksTo",f"(I)L{props};"),("ARETURN",)]}
        bucket = ("INVOKEVIRTUAL",fluid,"bucket",f"()L{builder};")
        chain = [("STORE","2"),("LOAD","2"),bucket,callback,
                 ("INVOKEVIRTUAL",builder,"properties",f"(L{fluids.OPERATOR};)L{builder};"),
                 ("INVOKEVIRTUAL",builder,"register","()Lcom/tterrag/registrate/util/entry/ItemEntry;"),
                 ("POP",),("LOAD","2"),fluids.REGISTRATE_REGISTER,("PUTSTATIC","demo/Fluids","INK",f"L{fluids.ENTRY};")]
        initial = ({"minecraft:max_stack_size":1}, False, "minecraft:bucket")
        self.assertEqual(fluids.registrate_bucket(methods,chain,initial),
                         ({"minecraft:max_stack_size":8}, False, "minecraft:bucket"))
        # The same call on fresh settings is not a mutation of this bucket.
        factory = {option: [("STATIC",),*constructor(props),*methods[option][2:]]}
        for source, body in [(factory,chain), (methods,[*chain[:-3],("LOAD","1"),*chain[-2:]]),
                             (methods,[*chain[:3],("INVOKESTATIC","demo/Factory","mutate","()V"),*chain[3:]])]:
            with self.subTest(body=body), self.assertRaises(ValueError):
                fluids.registrate_bucket(source,body,initial)
        self.assertEqual(initial[0], {"minecraft:max_stack_size":1})

    def test_forge_bucket_does_not_invent_crafting_or_confuse_consumption(self):
        props, bucket = fluids.PROPS, fluids.BUCKET
        key = ("demo/Fluids","INK",fluids.FORGE_HOLDER)
        factory = ("demo/Items","ink","()Lnet/minecraft/world/item/Item;")
        base = [("STATIC",),("NEW",bucket),("DUP",),("GETSTATIC",*key),*constructor(props)]
        end = [("INVOKESPECIAL",bucket,"<init>",f"(Ljava/util/function/Supplier;L{props};)V"),("ARETURN",)]
        mapped = [("GETSTATIC","net/minecraft/world/item/Items","f_42446_","Lnet/minecraft/world/item/Item;"),
                  ("INVOKEVIRTUAL",props,"m_41495_",f"(Lnet/minecraft/world/item/Item;)L{props};")]
        self.assertEqual(fluids.deferred_bucket({factory:base+end},factory,key), ({},False,None))
        self.assertEqual(fluids.deferred_bucket({factory:base+mapped+end},factory,key), ({},False,"minecraft:bucket"))
        for fields, source in [(mapped,(key[0],"OTHER",key[2])), (mapped*2,key),
                               ([mapped[0],("INVOKEVIRTUAL",props,"usingConvertsTo",mapped[1][3])],key)]:
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                fluids.deferred_bucket({factory:base+fields+end},factory,source)

    def test_literal_builder_projections_reject_duplicate_or_dynamic_values(self):
        owner = fluids.NEO_PROPERTIES
        body = [("INT", "1400"), ("INVOKEVIRTUAL", owner, "density", f"(I)L{owner};"),
                ("INT", "2000"), ("INVOKEVIRTUAL", owner, "viscosity", f"(I)L{owner};")]
        self.assertEqual(fluids.literal_properties(body, owner), {"density": 1400, "viscosity": 2000})
        for changed in (body + body[:2], [("LOAD", "1"), *body[1:]], body + [("GOTO",)]):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                fluids.literal_properties(changed, owner)

    def test_preserves_typed_bucket_sound_fields_without_treating_them_as_physics(self):
        owner = fluids.FORGE_TYPE + "$Properties"
        action_owner = "net/minecraftforge/common/SoundActions"
        action = "Lnet/minecraftforge/common/SoundAction;"
        event = "net/minecraft/sounds/SoundEvent"
        field = ("demo/Sounds", "LOW_SPLASH", fluids.FORGE_HOLDER)
        setter = ("INVOKEVIRTUAL", owner, "sound", f"({action}L{event};)L{owner};")
        code = [("GETSTATIC", action_owner, "BUCKET_FILL", action), ("GETSTATIC", *field),
                ("INVOKEVIRTUAL", fluids.FORGE_HOLDER[1:-1], "get", "()Ljava/lang/Object;"),
                ("CHECKCAST", event), setter]
        sound_fields = {}
        self.assertEqual(fluids.literal_properties(code, owner, metadata=True, sound_fields=sound_fields), {})
        self.assertEqual(sound_fields, {"fill": field})
        self.assertEqual(fluids.project_bucket_sounds(sound_fields, {field: "demo:low_splash"}),
                         {"fill": "demo:low_splash"})
        self.assertEqual(fluids.project_bucket_sounds({}, {}), {})
        neo_owner = fluids.NEO_PROPERTIES
        neo_action = "Lnet/neoforged/neoforge/common/SoundAction;"
        vanilla = ("net/minecraft/sounds/SoundEvents", "BUCKET_EMPTY_LAVA", f"L{event};")
        native_fields = {}
        self.assertEqual(fluids.literal_properties([
            ("GETSTATIC", "net/neoforged/neoforge/common/SoundActions", "BUCKET_EMPTY", neo_action),
            ("GETSTATIC", *vanilla),
            ("INVOKEVIRTUAL", neo_owner, "sound", f"({neo_action}L{event};)L{neo_owner};"),
        ], neo_owner, metadata=True, sound_fields=native_fields), {})
        self.assertEqual(fluids.project_bucket_sounds(native_fields, {}),
                         {"empty": "minecraft:item.bucket.empty_lava"})
        for broken in (code * 2, code[:-2] + [("CHECKCAST", "demo/Other"), setter]):
            with self.assertRaises(ValueError):
                fluids.literal_properties(broken, owner, metadata=True, sound_fields={})
        with self.assertRaisesRegex(ValueError, "unresolved"):
            fluids.project_bucket_sounds(sound_fields, {})

    def test_deferred_fluid_identity_cannot_cross_wire_source_and_flow(self):
        holder = fluids.FORGE_HOLDER
        target = ("demo/Fluids", "SRC", holder)
        ref = ("GETSTATIC", "demo/Fluids", "REG", f"L{fluids.FORGE};")
        binding = ("demo/Fluids", "source", "()Lnet/minecraft/world/level/material/FlowingFluid;")
        decl = [ref, ("STRING", "demo_source"), ("LAMBDA", "get", fluids.SUPPLIER, "STATIC", *binding),
                fluids.FORGE_REGISTER, ("PUTSTATIC", *target)]
        self.assertEqual(fluids.deferred_binding({target: decl}, target), ("demo_source", binding))
        with self.assertRaisesRegex(ValueError, "deferred declaration"):
            fluids.deferred_binding({target: [*decl[:2], ("GETSTATIC", *target), *decl[3:]]}, target)

    def test_reviewed_native_lifecycle_glue_keeps_data_order_and_selects_exact_abi(self):
        from unittest import mock

        fields = {("demo/Fluids", name.upper(), f"L{fluids.ENTRY};"): name
                  for name in ("fizz", "amber")}
        names = ("fizz", "amber")  # Preserve declaration order, not bucket sort order.
        reg = SimpleNamespace(
            labels={"demo": {f"item.demo.{name}_bucket": f"{name.title()} Bucket" for name in names}},
            models={f"demo:{name}_bucket" for name in names},
        )
        release = SimpleNamespace(hashes={
            ("assets", f"assets/demo/{path}"): "reviewed"
            for name in names
            for path in (f"blockstates/{name}.json", f"textures/block/{name}_still.png",
                         f"textures/block/{name}_flowing.png")
        })

        def native(methods, declaration, *, sound_fields=None):
            return (declaration, f"{declaration}_flowing", declaration, f"{declaration}_bucket",
                    [f"block/{declaration}_still", f"block/{declaration}_flowing"], {"viscosity": 1250})

        def bucket(methods, declaration, library):
            return {"minecraft:max_stack_size": 1}, None, "minecraft:bucket"

        with (mock.patch.object(fluids, "assignments", return_value=fields),
              mock.patch.object(fluids, "registrate_native", side_effect=native),
              mock.patch.object(fluids, "registrate_bucket", side_effect=bucket)):
            for abi, backend in ((1, "require_native"), (2, "require_placement")):
                with self.subTest(abi=abi):
                    policy = dict(namespace="demo", abi=abi, rows=[
                        dict(field=f"demo/Fluids#{name.upper()}") for name in names
                    ], bucket_items={})
                    old = fluids.select_native(release, reg, {}, policy)
                    chosen = fluids.select_native(release, reg, {}, policy | {"registration_glue": True})
                    self.assertEqual(chosen, old | {"native_registration_glue": True})
                    legacy = fluids.module(old)
                    generated = fluids.module(chosen)
                    suffix = (
                        "\npub(crate) fn register_native_fluids(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {\n"
                        f"    let fluids = moddedmc_api::fluid_world::{backend}()\n"
                        "        .map_err(|_| RegistrationError::InvalidDefinition)?;\n"
                        "    register_bucket_items(registry)?;\n"
                        "    for fluid in RELEASE_FLUIDS {\n"
                        "        fluids.register(registry, fluid)?;\n"
                        "    }\n"
                        "    Ok(())\n"
                        "}\n"
                    ).encode()
                    self.assertEqual(generated, legacy + suffix)
                    self.assertLess(generated.index(b'source: "demo:fizz"'),
                                    generated.index(b'source: "demo:amber"'))
                    self.assertEqual(fluids.module(old | {"native_registration_glue": False}), legacy)
                    self.assertEqual(fluids.summary(chosen)["resources"], 0)
                    fluids.check_update(old, chosen)
                    for invalid in (None, {"demo:other_bucket": old["native_buckets"]["demo:fizz_bucket"]},
                                    {"demo:fizz_bucket": old["native_buckets"]["demo:fizz_bucket"]}):
                        with self.assertRaisesRegex(ValueError, "complete bucket items"):
                            fluids.native_module(chosen["native_rows"], abi, invalid, registration_glue=True)
                    without_buckets = {k: v for k, v in policy.items() if k != "bucket_items"}
                    with self.assertRaisesRegex(ValueError, "requires reviewed bucket items"):
                        fluids.select_native(release, reg, {}, without_buckets | {"registration_glue": True})
                    with self.assertRaisesRegex(ValueError, "reviewed rows"):
                        fluids.select_native(release, reg, {}, policy | {"registration_glue": 1})

    def test_native_updates_keep_registry_identities_and_generate_no_asset_files(self):
        ids = ["demo:fizz", "demo:fizz_flowing", "demo:fizz", "demo:fizz_bucket",
               "demo:block/fizz_still", "demo:block/fizz_flowing"]
        rows = [(ids, "Fizz Bucket", fluids.BASE_DEFAULTS, dict(light_level=1, fall_distance_modifier=0.5,
                                                               can_drown=True))]
        chosen = dict(native_rows=rows, native_abi=2, resources={})
        module = fluids.module(chosen)
        self.assertIn(b'NativeFluidDefinitionV2', module)
        self.assertIn(b'flowing: "demo:fizz_flowing"', module)
        self.assertIn(b'"fizz_bucket", "demo:item/fizz_bucket", "Fizz Bucket"', module)
        self.assertEqual(fluids.summary(chosen)["resources"], 0)
        fluids.check_update(chosen, chosen)
        changed = (["demo:other", *ids[1:]], *rows[0][1:])
        for other in [chosen | {"native_abi": 1}, chosen | {"native_rows": [changed]}]:
            with self.assertRaisesRegex(ValueError, "registration identities or ABI"):
                fluids.check_update(chosen, other)
