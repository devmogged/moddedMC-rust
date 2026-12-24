"""Exercise adoption and release changes in real handwritten fixture ports."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_batch
import port_blocks
import port_classfile
import port_factory_receivers
import port_item_profiles
import port_items
import port_item_maps
import port_modules
import port_native
import port_recipes
import port_spawns
from port_jar import Release, reuse_release_metadata
from port_test_fixture import JavaFixture


class MethodDescriptorProof(unittest.TestCase):
    def test_field_identity_and_local_slot_widths_have_one_parser(self):
        descriptor = "(J[D[[ILtrial/Owner;DLtrial/Tag;)V"
        expected = ["J", "[D", "[[I", "Ltrial/Owner;", "D", "Ltrial/Tag;"]
        self.assertEqual(port_classfile.method_descriptor(descriptor), (expected, "V"))
        self.assertEqual(port_item_profiles.java_parameters(descriptor), expected)
        self.assertEqual(port_item_profiles.parameter_slots(expected, 1), [1, 3, 4, 5, 6, 8])
        for bad in ("", "(V)V", "(I)", "(I)Vextra", "(L;)V", "(Ltrial//Owner;)V",
                    "([V)V", "(" + "[" * 256 + "I)V", "(" + "J" * 128 + ")V"):
            with self.subTest(bad=bad):
                self.assertIsNone(port_classfile.method_descriptor(bad))
                self.assertIsNone(port_item_profiles.java_parameters(bad))

    def test_direct_factory_counts_values_and_rejects_partial_signatures(self):
        factory = ("trial/Registry", "newItem", "([J)Ljava/lang/Object;")
        owner = "trial/Item"
        body = [("STATIC",), ("NEW", owner), ("DUP",), ("LOAD", "0"),
                ("INVOKESPECIAL", owner, "<init>", "([J)V"), ("ARETURN",)]
        self.assertEqual(port_items.direct_factory_type({factory: body}, factory), owner)
        for changed in ("([J)Vextra", "([JV)V", "([J)", "([J)I"):
            with self.subTest(changed=changed):
                self.assertIsNone(port_items.direct_factory_type(
                    {factory: [*body[:-2], ("INVOKESPECIAL", owner, "<init>", changed), body[-1]]}, factory))
        for malformed in ("(I)L;", "(I)Ltrial//Offer;", "(I)Ltrial/Offer;;", "([I)Ltrial/Offer;"):
            # The repeatable merchant operand reader supports only its reviewed
            # literal factory expressions, not arbitrary array arguments.
            call = [("INT", "1"), ("INVOKESTATIC", "trial/Offers", "offer", malformed)]
            with self.subTest(malformed=malformed), self.assertRaises(ValueError):
                port_classfile.factory_inputs(call, len(call))



class ReleaseMetadataReuse(unittest.TestCase):
    def test_content_digest_isolates_options_mutation_and_visitor_reads(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "source.jar"
            recipe = "data/trial/recipe/input.json"
            class_path = "trial/Owner.class"
            asset = "assets/trial/models/item/input.json"
            inputs = {class_path: b"class witness", asset: b"{}", "metadata.txt": b"not visited"}

            def write(result):
                value = {"type": "minecraft:crafting_shapeless", "ingredients": ["minecraft:stone"],
                         "result": {"id": result, "count": 1}}
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr(recipe, json.dumps(value))
                    for name, raw in inputs.items():
                        archive.writestr(name, raw)

            reads, original_read = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original_read(archive, name, *args, **kwargs)

            write("minecraft:stone")
            with patch.object(zipfile.ZipFile, "read", counted):
                with reuse_release_metadata():
                    first = Release(jar, normalize=False)
                    size = len(reads)
                    self.assertIn(recipe, reads)
                    key, = first.data
                    original_digest = first.sha256
                    first.data[key][0]["result"]["id"] = "minecraft:gold_ingot"
                    first.hashes.clear()
                    first.issues["invented"] = "mutated"
                    second = Release(jar, normalize=False)
                    self.assertEqual(len(reads), size)
                    self.assertEqual(second.sha256, original_digest)
                    self.assertEqual(second.data[key][0]["result"]["id"], "minecraft:stone")
                    self.assertTrue(second.hashes)
                    self.assertNotIn("invented", second.issues)
                    visited = []
                    actual = Release(jar, lambda kind, name, raw: visited.append((kind, name, raw)),
                                     normalize=False)
                    self.assertEqual(actual.hashes, second.hashes)
                    self.assertEqual(visited, [("class", class_path, inputs[class_path]),
                                               ("assets", asset, inputs[asset])])
                    self.assertEqual(reads[size:], [class_path, asset])
                    for options in (dict(normalize=True), dict(normalize=False, basin_bucket=81),
                                    dict(normalize=False, inventory_progression=True)):
                        at = len(reads)
                        Release(jar, **options)
                        self.assertGreater(len(reads), at)
                    size = len(reads)
                    write("minecraft:gold_ingot")
                    changed = Release(jar, normalize=False)
                    self.assertNotEqual(changed.sha256, original_digest)
                    self.assertEqual(changed.data[key][0]["result"]["id"], "minecraft:gold_ingot")
                    self.assertGreater(len(reads), size)
                size = len(reads)
                # End of the production batch frees the shared metadata.
                Release(jar, normalize=False)
                self.assertGreater(len(reads), size)


    def test_reviewed_registration_visitors_skip_irrelevant_asset_reinflation(self):
        from port_items import Registrations

        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "registration-assets.jar"
            clazz = "trial/Owner.class"
            lang = "assets/trial/lang/en_us.json"
            item = "assets/trial/models/item/input.json"
            state = "assets/trial/blockstates/input.json"
            block = "assets/trial/models/block/input.json"
            opaque = "assets/trial/textures/block/opaque.bin"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(clazz, b"class registration witness")
                archive.writestr(lang, b'{"item.trial.input":"Input"}')
                archive.writestr(item, b"{}")
                archive.writestr(state, b'{"variants":{"":{"model":"trial:block/input"}}}')
                archive.writestr(block, b"{}")
                archive.writestr(opaque, b"opaque archive asset")

            class AdditionalVisitor(Registrations):
                def __init__(self):
                    super().__init__()
                    self.seen = []

                def __call__(self, kind, name, raw):
                    super().__call__(kind, name, raw)
                    self.seen.append(name)

            wanted = Registrations()
            first = Release(jar, wanted, normalize=False)
            cold_blocks = port_blocks.BlockRegistrations()
            Release(jar, cold_blocks, normalize=False)
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            with patch.object(zipfile.ZipFile, "read", counted), reuse_release_metadata():
                Release(jar, normalize=False)
                reads.clear()
                warm = Registrations()
                actual = Release(jar, warm, normalize=False)
                self.assertEqual(reads, [clazz, lang, item])
                self.assertEqual((warm.labels, warm.models, warm.classes),
                                 (wanted.labels, wanted.models, wanted.classes))
                self.assertEqual(actual.hashes, first.hashes)
                reads.clear()
                warm_blocks = port_blocks.BlockRegistrations()
                actual = Release(jar, warm_blocks, normalize=False)
                self.assertEqual(reads, [clazz, lang, item, state, block])
                self.assertEqual((warm_blocks.states, warm_blocks.block_models, warm_blocks.models),
                                 (cold_blocks.states, cold_blocks.block_models, cold_blocks.models))
                self.assertEqual(actual.hashes, first.hashes)
                reads.clear()
                child = AdditionalVisitor()
                Release(jar, child, normalize=False)
                self.assertEqual(reads, [clazz, lang, item, state, block, opaque])
                self.assertEqual(reads, child.seen)


    def test_production_plan_shares_verified_archive_across_native_and_generated_phases(self):
        import port_plan

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar = root / "plan.jar"
            manifest = root / "releases.json"
            recipe = "data/trial/recipe/item.json"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(recipe, '{"type":"minecraft:crafting_shapeless","ingredients":[],"result":{"id":"minecraft:stone"}}')
            manifest.write_text(json.dumps([dict(port="mods/trial", jar=str(jar))]), encoding="utf-8")
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            def phase(*args, **kwargs):
                Release(jar, normalize=False)
                return {"drift": []}

            with (
                patch.object(zipfile.ZipFile, "read", counted),
                patch.object(port_batch, "scan", side_effect=phase),
                patch.object(port_batch, "native_report", side_effect=phase),
                patch.object(port_plan, "build", side_effect=phase),
                redirect_stdout(io.StringIO()),
            ):
                self.assertEqual(port_batch.main([str(manifest), "--plan", "--json"]), 0)
                self.assertEqual(reads, [recipe])
                Release(jar, normalize=False)
                self.assertEqual(reads, [recipe, recipe])  # no cache outside this actual plan

    def test_production_refresh_shares_goal_and_module_metadata(self):
        import port_goals

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar = root / "refresh.jar"
            member = "assets/trial/models/item/input.json"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr(member, "{}")
            reads, original = [], zipfile.ZipFile.read

            def counted(archive, name, *args, **kwargs):
                reads.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            def goals(*args, **kwargs):
                release = Release(jar, normalize=False)
                return {"releases": [dict(jar=str(jar), sha256=release.sha256)]}

            def prepare(*args, **kwargs):
                Release(jar, normalize=False)
                return {}, {}, {"modules": {"settings": {}}}

            with (
                patch.object(zipfile.ZipFile, "read", counted),
                patch.object(port_goals, "batch", side_effect=goals),
                patch.object(port_modules, "prepare", side_effect=prepare),
            ):
                self.assertEqual(len(port_modules.refresh([dict(port=str(root), jar=str(jar))])), 1)
                self.assertEqual(reads, [member])
                Release(jar, normalize=False)
                self.assertEqual(reads, [member, member])


class IndependentGameplayModules(unittest.TestCase):
    def test_adopt_independent_owner_without_replacing_existing_port_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            port = Path(tmp) / "trial"
            (port / "src").mkdir(parents=True)
            (port / "Cargo.toml").write_text("[package]\nname = 'trial'\n", encoding="utf-8")
            data = b'pub(crate) const FIRST: [&str; 1] = ["trial:first"];\n'
            mod = port_modules.OUTPUTS["machine_owners"]
            (port / mod).write_bytes(data)
            jar = port / "gameplay.jar"
            sha = "a" * 64
            rules = port / "machine_owners-rules.json"
            rules.write_text(json.dumps(dict(archive=dict(file=jar.name, sha256=sha))), encoding="utf-8")
            old = dict(format=1, package="trial", mods=["trial"], sha256="b" * 64,
                       modules=dict(settings=dict(path=port_modules.OUTPUTS["settings"], sha256="c" * 64)))
            record = port / port_modules.LOCK
            record.write_text(json.dumps(old), encoding="utf-8")
            current = dict(port=str(port), jar=jar, sha256=sha)

            def render(entry, names):
                self.assertEqual(names, {"machine_owners"})
                return ({**old, "sha256": sha, "modules": {"machine_owners": dict(path=mod)}},
                        {"machine_owners": data})

            with patch.object(port_modules, "render", side_effect=render):
                _, writes, lock = port_modules.prepare(port, current, None, ["machine_owners"])
                self.assertEqual(set(writes), {record})
                self.assertEqual(lock["sha256"], old["sha256"])
                self.assertEqual(lock["modules"]["settings"], old["modules"]["settings"])
                self.assertIn("machine_owners", lock["modules"])
                (port / mod).write_bytes(b"locally changed")
                with self.assertRaisesRegex(ValueError, "adoption requires an exact generated match"):
                    port_modules.prepare(port, current, None, ["machine_owners"])
            with self.assertRaises(ValueError):
                port_modules.prepare(port, {**current, "sha256": "d" * 64}, None, ["machine_owners"])


class ReleasedMachineBooks(unittest.TestCase):
    def test_two_books_share_only_stable_data_and_keep_exact_types(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "machines.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                for family in ("charge", "roll"):
                    archive.writestr(f"data/demo/recipe/{family}.json", json.dumps({"type": f"demo:{family}"}))
            release = Release(jar, normalize=False)
            charging = dict(rust_module="charging", book="Book", loader="items",
                            return_generation=True, types=["demo:charge"])
            rolling = dict(rust_module="rolling", book="Book", loader="typed_items",
                           return_generation=False, types=["demo:roll"])
            rules = dict(charging, profiles={"rolling": rolling})
            result = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, rules))
            self.assertTrue(result.startswith(port_recipes.machine_recipe_module(charging)))
            self.assertEqual(result.count(b"static CACHE: RecipeCache<Book>"), 2)
            self.assertIn(b"pub(crate) mod rolling", result)
            self.assertIn(b'demo:roll', result)
            self.assertIn(b'item_recipe_book', result)
            for invalid in (
                dict(rolling, types=["demo:unknown"]),
                dict(rolling, profiles={"recursive": rolling}),
                dict(rolling, fluid_recipes={"namespace": "demo"}),
                dict(rolling, types=["demo:roll", "demo:charge"]),
            ):
                with self.assertRaises(ValueError):
                    port_recipes.machine_recipe_policy(release, dict(charging, profiles={"rolling": invalid}))

    def test_machine_serializer_follows_the_stored_constructor_not_nearby_literals(self):
        owner = "demo/CookingRecipes"
        root = "net/minecraftforge/registries/DeferredRegister"
        holder = "Lnet/minecraftforge/registries/RegistryObject;"
        recipe = "demo/CustomerRecipe"
        serializer = "net/minecraft/world/item/crafting/SimpleCookingSerializer"
        factory = f"()L{serializer}$CookieBaker;"
        supplier = (owner, "lambda$recipe$0", "()Lnet/minecraft/world/item/crafting/RecipeSerializer;")
        static = (owner, "<clinit>", "()V")
        rules = dict(owner=owner, field="FURNACE", serializer=serializer, recipe=recipe)
        reg = [
            ("STATIC",),
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "RECIPE_SERIALIZER",
                "Lnet/minecraft/resources/ResourceKey;"),
            ("STRING", "demo"),
            ("INVOKESTATIC", root, "create", f"(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)L{root};"),
            ("PUTSTATIC", owner, "REGISTRAR", f"L{root};"),
            ("GETSTATIC", owner, "REGISTRAR", f"L{root};"),
            ("STRING", "furnace"),
            ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC", *supplier),
            ("INVOKEVIRTUAL", root, "register", f"(Ljava/lang/String;Ljava/util/function/Supplier;){holder}"),
            ("PUTSTATIC", owner, "FURNACE", holder),
            ("RETURN",),
        ]
        build = [
            ("STATIC",), ("NEW", serializer), ("DUP",),
            ("LAMBDA", "cook", factory, "CONSTRUCTOR", recipe, "<init>", "()V"),
            ("INT", "100"),
            ("INVOKESPECIAL", serializer, "<init>", f"({factory[2:]}I)V"),
            ("ARETURN",),
        ]
        self.assertEqual(port_recipes.recipe_serializer_source({static:reg, supplier:build}, rules,
                                                                "demo:furnace"), {"default_ticks":100})
        for registration, allocation, recipe_type in (
            (reg[:5] + [("GETSTATIC", owner, "OTHER", f"L{root};")] + reg[6:], build, "demo:furnace"),
            (reg, build[:4] + [("INT", "75"), ("IADD",)] + build[4:], "demo:furnace"),
            (reg, build[:3] + [(*build[3][:4], "demo/OtherRecipe", *build[3][5:])] + build[4:], "demo:furnace"),
            (reg, build, "unrelated:furnace"),
        ):
            with self.assertRaisesRegex(ValueError, "unverified machine serializer"):
                port_recipes.recipe_serializer_source({static:registration, supplier:allocation}, rules, recipe_type)

class ReleasedPlacement(unittest.TestCase):
    def test_property_receives_actual_direction_from_the_only_returning_path(self):
        b=port_blocks; side=("port/Barrel","FACING")
        m=(*side[:1],"place",f"(L{b._PCTX};)L{b.STATE};")
        prop=("GETSTATIC",*side,f"L{b._PPROP}EnumProperty;")
        get=("INVOKEVIRTUAL",b._PCTX,"getNearestLookingDirection",f"()L{b._PDIR};")
        direct=[("INSTANCE",),("LOAD","0"),("INVOKEVIRTUAL",side[0],"defaultBlockState",f"()L{b.STATE};"),
                prop,("LOAD","1"),get,b._OPPOSITE,b._PSET,("CHECKCAST",b.STATE),("ARETURN",)]
        policy={"property":side}
        self.assertEqual(b.placement_write({},m,direct,policy),"NearestOpposite")
        for divergent in (direct[:1]+[("GOTO","6")]+direct[1:],direct[:3]+[prop]+direct[3:],
                          direct[:4]+[("LOAD","2")]+direct[5:],direct[:6]+direct[7:],
                          direct[:-1]+[("POP",),("LOAD","0"),("ARETURN",)],
                          direct[:5]+[("INVOKEVIRTUAL","port/Other",*get[2:])]+direct[6:]):
            with self.assertRaises(ValueError): b.placement_write({},m,divergent,policy)
        with self.assertRaises(ValueError): b.placement_write({},(*m[:2],"()V"),direct,policy)

    def test_compiler_switch_rejects_unguarded_or_redirected_missing_field_writes(self):
        b=port_blocks; owner="port/Mode$1"; cls="port/Mode"
        ops=[("STATIC",),("INVOKESTATIC",cls,"values",f"()[L{cls};"),("ARRAYLENGTH",),("INT_ARRAY",),
             ("PUTSTATIC",owner,"cases","[I"),("GETSTATIC",owner,"cases","[I"),("GETSTATIC",cls,"WEST",f"L{cls};"),
             ("INVOKEVIRTUAL",cls,"ordinal","()I"),("INT","3"),("IASTORE",),("GOTO","11"),("STORE","0"),("RETURN",)]
        code=(owner,"<enum-switch-init>","()V"); guards=(owner,"<enum-switch-guards>","()V")
        methods={code:ops,guards:[("MISSING","4","9","10")]}
        self.assertEqual(b.enum_switch_assignments(methods,owner),{"cases":{"3":"WEST"}})
        for rest in ([],[("MISSING","3","9","10")],[("MISSING","4","9","11")]):
            with self.assertRaises(ValueError): b.enum_switch_assignments({**methods,guards:rest},owner)
        with self.assertRaises(ValueError):
            b.enum_switch_assignments({**methods,code:ops[:9]+[("POP",)]+ops[10:]},owner)


class ReleasedComparator(unittest.TestCase):
    def test_fraction_recipient_precision_and_same_storage(self):
        b = port_blocks
        block, entity, tank = "pack/Block", "pack/Entity", "pack/FluidInventory"
        ratio = (entity, "getFillState", "()F")
        handler = (block, "getAnalogOutputSignal", b._SIGNAL_DESCRIPTOR)
        boxed = f"(L{entity};)Ljava/lang/Integer;"
        lift = (block, "lambda$analogue$8", boxed)
        receiver = ("GETFIELD", entity, "tank", f"L{tank};")
        code = {
            handler: [
                ("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"), ("LOAD", "3"),
                ("INVOKEVIRTUAL", block, "getBlockEntityOptional", b._SIGNAL_ENTITY_LOOKUP),
                (*b._SIGNAL_LAMBDA, "VIRTUAL", entity, "getControllerBE", f"()L{entity};"), b._SIGNAL_MAP,
                (*b._SIGNAL_LAMBDA, "STATIC", *lift), b._SIGNAL_MAP, ("INT", "0"), b._SIGNAL_BOX,
                ("INVOKEVIRTUAL", "java/util/Optional", "orElse", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                ("CHECKCAST", "java/lang/Integer"), ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
                ("IRETURN",),
            ],
            lift: [
                ("STATIC",), ("LOAD", "0"), ("INVOKEVIRTUAL", *ratio), ("F2D",),
                ("INVOKESTATIC", b._SIGNAL_RATIO, "fractionToRedstoneLevel", "(D)I"), b._SIGNAL_BOX, ("ARETURN",),
            ],
            ratio: [
                ("INSTANCE",), ("LOAD", "0"), receiver, ("INVOKEVIRTUAL", tank, "getFluidAmount", "()I"),
                ("I2F",), ("LOAD", "0"), receiver, ("INVOKEVIRTUAL", tank, "getCapacity", "()I"),
                ("I2F",), ("FDIV",), ("FRETURN",),
            ],
        }
        self.assertEqual(b.fraction_comparator(code, block, handler[1]), entity)
        for method, index, substitute in (
            (handler, 5, (*b._SIGNAL_LAMBDA, "VIRTUAL", entity, "getControllerIfUnloaded", f"()L{entity};")),
            (handler, 9, ("INT", "15")),
            (lift, 3, ("I2D",)),
            (ratio, 6, ("GETFIELD", entity, "displayTank", f"L{tank};")),
            (ratio, 7, ("INVOKEVIRTUAL", tank, "getFluidAmount", "()I")),
        ):
            changed = dict(code)
            changed[method] = original = list(code[method])
            original[index] = substitute
            with self.assertRaises(ValueError):
                b.fraction_comparator(changed, block, handler[1])


class ReleasedFuels(unittest.TestCase):
    def test_registered_delegate_preserves_actual_item_stack_and_furnace_recipe(self):
        from port_registrate import ENTRY, constant_burn
        sig = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/item/crafting/RecipeType;)I"
        field = ("items/Registry","PELLET","L"+ENTRY+";")
        fields = {field:("pellet","items/Pellet")}
        pellet = [("INSTANCE",),("INT","6400"),("IRETURN",)]
        block = [("INSTANCE",),("GETSTATIC",*field),("INVOKEVIRTUAL",ENTRY,"get","()Ljava/lang/Object;"),
                 ("CHECKCAST","items/Pellet"),("LOAD","1"),("LOAD","2"),("INVOKEVIRTUAL","items/Pellet","getBurnTime",sig),
                 ("INT","9"),("IMUL",),("IRETURN",)]
        fs = {"block":block,"pellet":pellet}
        self.assertEqual(constant_burn("block",fs,fields,sig),57600)
        for wrong in ([*block[:4],("ACONST_NULL",),*block[5:]], [*block[:-2],("IADD",),block[-1]],
                      [*block[:3],("CHECKCAST","items/Other"),*block[4:]], [*block[:7],("INT","500000"),*block[8:]]):
            with self.assertRaises(ValueError):
                constant_burn("block",dict(fs,block=wrong),fields,sig)
        with self.assertRaisesRegex(ValueError,"cyclic"):
            constant_burn("block",fs,{field:("block","items/Pellet")},sig)

    def test_saved_range_is_unsigned_but_data_representation_is_signed(self):
        maps = dict(compost={}, item_fuels={"demo:pellet": 6400},
                    block_fuels={"demo:fuel_block": 57600}, excluded=[])
        commands = list(port_item_maps.steps(maps))
        self.assertTrue(any("lit_total_time:-7936s" in c for c in commands))
        self.assertTrue(any("lit_total_time:6400s" in c for c in commands))

    def test_fuel_sources_keep_the_original_loader_and_hold_unrepresentable_durations(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root)/"fuels.jar"
            with zipfile.ZipFile(path,"w") as z:
                z.writestr("META-INF/neoforge.mods.toml",'modLoader="javafml"\n[[mods]]\nmodId="demo"')
                z.writestr("data/"+port_item_maps.FUEL, json.dumps({"values":{
                    "demo:short":{"burn_time":65535},"demo:too_long":{"burn_time":65536}}}))
            release=Release(path)
            policy=dict(namespace="demo",item_fuels=["demo:short","demo:too_long"],
                        release_fuels={"neoforge_map":port_item_maps.FUEL},held_above_u16=["demo:too_long"])
            self.assertEqual(port_item_maps.reviewed(release,policy)["item_fuels"],{"demo:short":65535})
            with self.assertRaisesRegex(ValueError,"oversized"):
                port_item_maps.reviewed(release,dict(policy,held_above_u16=[]))
            with self.assertRaisesRegex(ValueError,"loader"):
                port_item_maps.reviewed(release,dict(policy,release_fuels={"forge_1_20_1_item_tags":["wooden_doors"]}))

    def test_forge_tag_fuel_never_treats_nonflammable_or_conditional_wood_as_positive(self):
        with tempfile.TemporaryDirectory() as root:
            path=Path(root)/"woods.jar"
            with zipfile.ZipFile(path,"w") as z:
                z.writestr("META-INF/mods.toml",'modLoader="javafml"\n[[mods]]\nmodId="demo"\n'
                    '[[dependencies.demo]]\nmodId="forge"\nmandatory=true\nversionRange="[47.0,)"')
                z.writestr("pack.mcmeta",'{"pack":{"pack_format":15}}')
                z.writestr("data/minecraft/tags/items/wooden_doors.json",json.dumps({"values":["demo:oak","demo:warped"]}))
                z.writestr("data/minecraft/tags/items/non_flammable_wood.json",json.dumps({"values":["demo:warped"]}))
                z.writestr("assets/demo/blockstates/oak.json","{}")
            release=Release(path);policy=dict(namespace="demo",release_fuels={"forge_1_20_1_item_tags":["wooden_doors"]})
            self.assertEqual(port_item_maps.reviewed(release,policy)["block_fuels"],{"demo:oak":200})
            for patch in ({"replace":True},{"values":["#demo:nested"]},{"forge:conditions":[]}):
                tag="minecraft/tags/item/wooden_doors.json"
                old=release.data[tag];release.data[tag]=(dict(old[0],**patch),b"")
                with self.assertRaises(ValueError):
                    port_item_maps.reviewed(release,policy)
                release.data[tag]=old


class ModuleUpdates(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_modules, "ROOT", self.root))
        self.old = self.jar("old", 2)
        self.new = self.jar("new", 7)
        self.port = self.project("demo")
        self.output = self.port / "src/release_spawns.rs"
        self.lock = self.port / port_modules.LOCK

    def jar(self, name, weight, *, bay=True, mod="demo"):
        jar = self.root / (name + ".jar")
        with zipfile.ZipFile(jar, "w") as release:
            release.writestr("fabric.mod.json", json.dumps(dict(id=mod)))
            for biome in (["bay", "lake"] if bay else ["lake"]):
                release.writestr(f"data/demo/worldgen/biome/{biome}.json", json.dumps(dict(
                    spawners=dict(water_ambient=[dict(type="demo:eel", weight=weight, minCount=1, maxCount=2)]))))
        return str(jar)

    def project(self, name):
        port = self.root / "mods" / name
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n')
        (port / "src/lib.rs").write_text("mod release_spawns;\n")
        rules = port / "spawn-rules.json"
        rules.write_text('{"demo:eel":{"location":"in_water","carrier_rules":false}}')
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([self.old, "--port", str(port), "--spawns", str(rules), "--write"]), 0)
        return port

    def adopt(self, port, write=True):
        return port_modules.refresh([dict(jar=self.old, port=str(port))], ["spawn"], write=write, explicit=True)

    def update(self, *ports, jar=None, against=None, write=True):
        entries = [dict(port=str(p), jar=jar or self.new, against=against or self.old) for p in ports]
        return port_modules.refresh(entries, write=write)

    def test_adopt_reproducible_machine_wrapper_from_a_pinned_family(self):
        jar = self.root / "charger.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            z.writestr("data/demo/recipe/charging/single.json", '{"type":"demo:charging"}')
        rules = dict(rust_module="charging", book="Book", loader="items",
                     return_generation=True, types=["demo:charging"])
        (self.port / "machine-rules.json").write_text(json.dumps(rules))
        module = self.port / port_recipes.MACHINE_MODULE
        release = Release(jar, normalize=False)
        module.write_bytes(port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, rules)))
        result = port_modules.refresh([dict(jar=str(jar), port=str(self.port))],
                                      ["machine"], write=True, explicit=True)
        self.assertEqual(result[0]["modules"], ["machine"])
        self.assertEqual(port_modules.read_lock(self.port)["sha256"], release.sha256)
        self.assertIn("item_recipe_book::<Book>", module.read_text())
        self.assertIn("Option<(u64, Arc<Book>)>", module.read_text())
        with self.assertRaisesRegex(ValueError, "missing in pinned release"):
            port_recipes.machine_recipe_policy(release, dict(rules, types=["demo:unobserved"]))
        with self.assertRaisesRegex(ValueError, "reviewed native"):
            port_recipes.machine_recipe_policy(release, dict(rules, rust_module="other::arbitrary"))
        with self.assertRaisesRegex(ValueError, "reviewed native"):
            port_recipes.machine_recipe_policy(release, dict(rules, ingredient="guess"))
        plain = port_recipes.machine_recipe_module(rules)
        strict = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, ingredient="item_tag_union")))
        legacy = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, ingredient="legacy_create_union")))
        self.assertTrue(strict.startswith(plain))
        self.assertTrue(legacy.startswith(plain))
        self.assertIn(b"append_ingredient(entry, tags, items)?;", strict)
        self.assertIn(b'items.extend(tags(value.get("tag")?.as_str()?));', strict)
        self.assertNotIn(b"strip_prefix", strict)
        self.assertIn(b"append_ingredient(entry, tags, items);", legacy)
        self.assertIn(b"strip_prefix('#')", legacy)
        self.assertIn(b'format!("minecraft:{id}")', legacy)
        with self.assertRaisesRegex(ValueError, "reviewed native"):
            port_recipes.machine_recipe_policy(release, dict(rules, result="coerce"))
        wrapped = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, result="legacy_wrapped")))
        single = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, result="fields_f32")))
        double = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(
            release, dict(rules, result="fields_f64")))
        self.assertIn(b"Wrapped { item: ResultItem }", wrapped)
        self.assertIn(b'value.as_f64()? as f32', single)
        self.assertIn(b'Option<(&str, i32, f64)>', double)
        self.assertNotIn(b'as f32', double)
        for emitted in (wrapped, single, double):
            self.assertTrue(emitted.startswith(plain))

    def test_unified_machine_codecs_delegate_but_legacy_output_is_stable(self):
        jar = self.root / "codecs.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            for _, family, _, _ in port_recipes.MACHINE_CODECS.values():
                ns, name = family.split(":")
                z.writestr(f"data/{ns}/recipe/machine.json", json.dumps({"type": family}))
        release = Release(jar, normalize=False)
        for codec, (loader, family, ingredient, result) in port_recipes.MACHINE_CODECS.items():
            with self.subTest(codec=codec):
                old = dict(rust_module="recipes", book="Book", loader=loader,
                           return_generation=False, types=[family], ingredient=ingredient, result=result)
                new = {k: v for k, v in old.items() if k not in ("ingredient", "result")}
                new["codec"] = codec
                old_rust = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, old))
                rendered = port_recipes.machine_recipe_module(port_recipes.machine_recipe_policy(release, new))
                # Old locked transitional adapters remain self-contained.
                self.assertNotIn(b"moddedmc_processing_results", old_rust)
                self.assertNotIn(b"moddedmc_processing_ingredients", old_rust)
                self.assertIn(b"fn append_ingredient(", old_rust)
                # Named releases bind an envelope but do not generate another decoder.
                self.assertNotIn(b"fn append_ingredient(", rendered)
                self.assertNotIn(b"fastnbt::", rendered)
                self.assertIn(b"item_template as result_template, roll_processing_count", rendered)
                self.assertEqual(rendered.count(b"moddedmc_processing_ingredients::RecipeInput::compile("), 1)
                self.assertIn(b"moddedmc_processing_results::predicate_stack(", rendered)
                self.assertIn(b"moddedmc_processing_results::predicate_component,", rendered)
                self.assertIn(
                    b"append_legacy_processing as append_ingredient" if codec == "create_processing"
                    else b"strict_item_tag_union as ingredient_items",
                    rendered,
                )
                if codec == "charging":
                    self.assertIn(b"pub(crate) use moddedmc_processing_results::result_fields;", rendered)
                elif codec == "energising":
                    self.assertIn(b"Some((id, count, chance as f32))", rendered)
                if codec == "create_processing":
                    self.assertIn(b'#[serde(alias = "heatRequirement")]', rendered)
                    self.assertIn(b'single_recipe_input(&self.ingredients, self.ingredient.as_ref())', rendered)
                else:
                    self.assertIn(f'== "{family}"'.encode(), rendered)
                    self.assertIn(b'single_recipe_input(self.raw.get("ingredients")?.as_array()?, None)', rendered)
                    cap = 16 if codec == "charging" else 4
                    self.assertIn(f'bounded_recipe_results(results, {cap})'.encode(), rendered)
                    self.assertEqual(b'None => Some(0)' in rendered, codec == "energising")
                with self.assertRaisesRegex(ValueError, "one reviewed machine codec"):
                    port_recipes.machine_recipe_policy(release, dict(new, ingredient=ingredient))
                other = next(x[1] for x in port_recipes.MACHINE_CODECS.values() if x[1] != family)
                with self.assertRaisesRegex(ValueError, "released recipe family"):
                    port_recipes.machine_recipe_policy(release, dict(new, types=[other]))
                native = codec == "create_processing"
                profile = "exclude_manual_only" if native else "all"
                policy = port_recipes.machine_recipe_policy(release, dict(new, file_policy=profile))
                walk = port_recipes.machine_recipe_module(policy)
                self.assertTrue(walk.endswith(port_recipes.machine_codec_module(new).encode()))
                self.assertIn(b'_manual_only.json' if native else b'item_recipe_book_filtered', walk)
                with self.assertRaisesRegex(ValueError, "resource policy"):
                    port_recipes.machine_recipe_policy(
                        release, dict(new, file_policy="all" if native else "exclude_manual_only"))
                with self.assertRaisesRegex(ValueError, "resource policy"):
                    port_recipes.machine_recipe_policy(release, dict(old, file_policy=profile))

    def test_map_refresh_expands_local_fuel_tags_and_protects_removed_entries(self):
        def release(name, ticks, remove):
            path = self.root / (name + ".jar")
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("fabric.mod.json", json.dumps({"id": "demo"}))
                z.writestr("data/demo/tags/item/cabinets.json",
                           json.dumps({"values": ["demo:oak", "demo:crimson"]}))
                z.writestr("data/" + port_item_maps.FUEL, json.dumps({
                    "values": {"#demo:cabinets": {"burn_time": ticks}}, "remove": remove}))
                for key in ("oak", "crimson"):
                    z.writestr("assets/demo/blockstates/" + key + ".json", "{}")
            return str(path)

        policy = self.port / "maps-rules.json"
        policy.write_text(json.dumps(dict(namespace="demo", tags=["demo:cabinets"])))
        old = release("original", 200, ["demo:crimson"])
        new = release("changed", 300, ["demo:crimson"])
        output = self.port / port_item_maps.OUTPUT
        with redirect_stdout(io.StringIO()):
            port_item_maps.main([old, "--port", str(self.port), "--write", "--scenario", str(self.root / "maps.txt")])
        self.assertNotIn("crimson", output.read_text())
        self.assertIn('lit=false] if data block', (self.root / "maps.txt").read_text())
        port_modules.refresh([dict(port=str(self.port), jar=old)], ["maps"], write=True, explicit=True)
        self.update(self.port, jar=new, against=old)
        self.assertIn('("demo:oak", 300)', output.read_text())
        with self.assertRaisesRegex(ValueError, "review retired or reclassified"):
            self.update(self.port, jar=release("retired", 300, []), against=new)
        self.assertNotIn("crimson", output.read_text())

    def test_adoption_and_update_preserve_manual_code_and_resume_before_lock_publication(self):
        args = [self.old, "--port-dir", str(self.port), "--modules", "--adopt", "spawn"]
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_batch.main(args), 1)
            self.assertFalse(self.lock.exists())
            self.assertEqual(port_batch.main([*args, "--write"]), 0)
            self.assertEqual(port_batch.main([self.old, "--port-dir", str(self.port), "--plan"]), 0)
            self.assertEqual(port_batch.main([self.new, "--port-dir", str(self.port), "--plan"]), 1)
        original = self.lock.read_bytes()
        manual = self.port / "src/lib.rs"
        manual.write_text("// keep this work\n")
        with self.assertRaisesRegex(ValueError, "recorded release"):
            self.update(self.port, against=self.new)
        preview, = self.update(self.port, write=False)
        self.assertEqual(preview["changes"], ["src/release_spawns.rs", "module-lock.json"])
        self.assertIn("weight: 2,", self.output.read_text())
        self.update(self.port)
        self.assertIn("weight: 7,", self.output.read_text())
        self.lock.write_bytes(original)
        resumed, = self.update(self.port)
        self.assertEqual(resumed["changes"], ["module-lock.json"])
        replay, = self.update(self.port)
        self.assertFalse(replay["changes"])
        self.assertEqual(manual.read_text(), "// keep this work\n")
        self.assertFalse((self.port / "release-lock.json").exists())

    def test_guard_every_port_before_writing_any_of_them(self):
        other = self.project("other")
        self.adopt(self.port)
        self.adopt(other)
        source = other / "src/release_spawns.rs"
        original = source.read_bytes()
        source.write_text("// changed")
        with self.assertRaisesRegex(ValueError, "locally edited"):
            self.update(self.port, other)
        self.assertIn("weight: 2,", self.output.read_text())
        self.assertEqual(source.read_text(), "// changed")
        source.unlink()
        with self.assertRaisesRegex(ValueError, "missing reviewed file"):
            self.update(other)
        source.write_bytes(original)
        policy = other / "spawn-rules.json"
        policy.write_text(policy.read_text().replace("false", "true"))
        with self.assertRaisesRegex(ValueError, "recorded policy"):
            self.update(other)
        policy.unlink()
        with self.assertRaisesRegex(ValueError, "missing rules"):
            self.update(other)
        self.assertEqual(source.read_bytes(), original)

    def test_generator_refresh_is_scoped_to_unchanged_reviewed_inputs(self):
        other = self.project("second")
        for port in (self.port, other):
            self.adopt(port)
        entries = [dict(port=str(port), jar=self.old) for port in (self.port, other)]
        manifest = self.root / "ports.json"
        manifest.write_text(json.dumps(entries))
        args = [str(manifest), "--modules", "--regenerate", "spawn"]
        old = self.output.read_bytes()
        lock = self.lock.read_bytes()
        manual = self.port / "src/lib.rs"
        manual.write_text("// optimized by hand")
        source = other / "src/release_spawns.rs"
        policy = other / "spawn-rules.json"
        rules = policy.read_bytes()
        optimized = b"// reviewed generator change\n" + old
        with patch.object(port_spawns, "module", return_value=optimized), redirect_stdout(io.StringIO()):
            self.assertEqual(port_batch.main(args), 1)
            with self.assertRaisesRegex(ValueError, "generator changed"):
                port_modules.refresh(entries, write=True)
            with self.assertRaisesRegex(ValueError, "recorded release"):
                port_modules.refresh([dict(entries[0], jar=self.new)], regenerate=["spawn"], write=True)
            source.write_text("// local tuning")
            with self.assertRaisesRegex(ValueError, "locally edited"):
                port_modules.refresh(entries, regenerate=["spawn"], write=True)
            self.assertEqual(source.read_text(), "// local tuning")
            source.write_bytes(old)
            policy.write_bytes(rules.replace(b"false", b"true"))
            with self.assertRaisesRegex(ValueError, "policy changed"):
                port_modules.refresh(entries, regenerate=["spawn"], write=True)
            policy.write_bytes(rules)
            with self.assertRaisesRegex(ValueError, "no reviewed output"):
                port_modules.refresh(entries, regenerate=["spawn", "motion"], write=True)
            self.assertEqual(self.output.read_bytes(), old)
            self.assertEqual(self.lock.read_bytes(), lock)
            self.assertEqual(port_batch.main([*args, "--write"]), 0)
            self.assertEqual(port_batch.main(args), 0)
        self.assertEqual(self.output.read_text(), optimized.decode().replace("\r\n", "\n"))
        self.assertEqual(source.read_bytes(), self.output.read_bytes())
        self.assertNotEqual(self.lock.read_bytes(), lock)
        self.assertEqual(manual.read_text(), "// optimized by hand")

    def test_require_review_for_retired_spawns_edits_and_tampered_paths(self):
        data = self.output.read_bytes()
        self.output.write_text("// manual")
        with self.assertRaisesRegex(ValueError, "exact generated match"):
            self.adopt(self.port)
        self.assertFalse(self.lock.exists())
        self.output.write_bytes(data)
        self.adopt(self.port)
        with self.assertRaisesRegex(ValueError, "retired spawn"):
            self.update(self.port, jar=self.jar("removed", 4, bay=False))
        with self.assertRaisesRegex(ValueError, "identity changed"):
            self.update(self.port, jar=self.jar("changed", 4, mod="other"))
        old = json.loads(self.lock.read_bytes())
        old["modules"]["spawn"]["path"] = "../lib.rs"
        self.lock.write_text(json.dumps(old))
        with self.assertRaisesRegex(ValueError, "invalid spawn path"):
            self.update(self.port)
        with self.assertRaisesRegex(ValueError, "directly under mods"):
            self.update(self.root)
        self.assertEqual(self.output.read_bytes(), data)

    def test_edit_during_another_ports_analysis_is_preserved(self):
        second = self.project("second")
        self.adopt(self.port)
        self.adopt(second)
        prepare = port_modules.prepare

        def concurrent(port, *args):
            if port == second:
                self.output.write_text("// work in progress")
            return prepare(port, *args)

        with patch.object(port_modules, "prepare", side_effect=concurrent):
            with self.assertRaisesRegex(ValueError, "inputs changed"):
                self.update(self.port, second)
        self.assertEqual(self.output.read_text(), "// work in progress")
        self.assertIn("weight: 2,", (second / "src/release_spawns.rs").read_text())


class PersistedModules(JavaFixture):
    owner = "trial/Machine"
    signature = "(Lnet/minecraft/nbt/CompoundTag;)V"

    def fixture_jar(self, label, key="Height"):
        self.compile_fixture({
            "net/minecraft/world/level/storage/ValueInput": """
                public interface ValueInput { java.util.Optional<Long> getLong(String key); }""",
            "net/minecraft/world/level/storage/ValueOutput": """
                public interface ValueOutput { void putLong(String key, long value); }""",
            "net/minecraft/nbt/CompoundTag": """
                public class CompoundTag {
                    public boolean getBoolean(String key) { throw new AssertionError(); }
                    public void putBoolean(String key, boolean value) { throw new AssertionError(); }
                    public int getInt(String key) { throw new AssertionError(); }
                    public void putInt(String key, int value) { throw new AssertionError(); }
                    public long getLong(String key) { throw new AssertionError(); }
                    public void putLong(String key, long value) { throw new AssertionError(); }
                }""",
            self.owner: """
                import net.minecraft.nbt.CompoundTag;
                public class Machine {
                    boolean window;
                    int height;
                    long seed;
                    CompoundTag other;
                    boolean controller() { return window; }
                    boolean secondary() { return height > 0; }
                    void receive(long value) { seed = value; }
                    static void optional(Machine cell, net.minecraft.world.level.storage.ValueInput tag) {
                        tag.getLong("Stored").ifPresent(value -> cell.receive(value));
                    }
                    static void adjusted(Machine cell, net.minecraft.world.level.storage.ValueInput tag) {
                        tag.getLong("Stored").ifPresent(value -> cell.receive(value + 1));
                    }
                    static void store(net.minecraft.world.level.storage.ValueOutput tag, long value) {
                        tag.putLong("Stored", value);
                    }
                    enum Mode { EXECUTE, SIMULATE }
                    void offer(long value, Mode mode) { if (mode == Mode.EXECUTE) seed = value; }
                    static void probe(Machine cell, net.minecraft.world.level.storage.ValueInput tag) {
                        tag.getLong("Stored").ifPresent(value -> cell.offer(value, Mode.SIMULATE));
                    }
                    void clobberScalar(CompoundTag tag) { setHeight(tag.getInt("Measure")); setHeight(0); }
                    void overwriteScalar(CompoundTag tag) { tag.putInt("Measure", height); tag.putLong("Other", seed); }
                    void setHeight(int value) { height = value; }
                    void readScalar(CompoundTag tag) { setHeight(tag.getInt("Measure")); }
                    void wrongScalarTag(CompoundTag tag) { setHeight(other.getInt("Measure")); }
                    void discardScalar(CompoundTag tag) { tag.getInt("Measure"); }
                    void writeScalar(CompoundTag tag) { tag.putInt("Measure", height); }
                    void readAfterDouble(long unused, double ignored, CompoundTag tag) {
                        setHeight(tag.getInt("Measure"));
                    }
                    void writeAfterDouble(long unused, double ignored, CompoundTag tag) {
                        tag.putInt("Measure", height);
                    }
                    void changedScalar(CompoundTag tag) { tag.putInt("Stored", height); }
                    void branchScalar(CompoundTag tag) { if (window) tag.putInt("Measure", height); }
                    void computedScalar(CompoundTag tag) { tag.putInt("Measure", height + 1); }
                    void duplicateScalar(CompoundTag tag) { tag.putInt("Measure", height); tag.putInt("Other", height); }
                    void load(CompoundTag nbt) {
                        if (controller()) {
                            window = nbt.getBoolean("Window");
                            height = nbt.getInt("HEIGHT_KEY");
                        }
                        seed = nbt.getLong("Seed");
                    }
                    private void ownRead(CompoundTag nbt) { seed = nbt.getLong("Seed"); }
                    void forwarding(CompoundTag nbt) { ownRead(nbt); }
                    void replaceTag(CompoundTag nbt) { ownRead(other); }
                    void branchOver(CompoundTag nbt) { if (controller()) return; ownRead(nbt); }
                    void publicRead(CompoundTag nbt) { seed = nbt.getLong("Seed"); }
                    void overridable(CompoundTag nbt) { publicRead(nbt); }
                    void save(CompoundTag nbt) {
                        if (controller()) {
                            nbt.putBoolean("Window", window);
                            nbt.putInt("HEIGHT_KEY", height);
                        }
                        nbt.putLong("Seed", seed);
                    }
                    void inverted(CompoundTag nbt) {
                        if (!controller()) nbt.putInt("HEIGHT_KEY", height);
                    }
                    void nested(CompoundTag nbt) {
                        if (controller() && secondary()) nbt.putInt("HEIGHT_KEY", height);
                    }
                    void wrongReceiver(CompoundTag nbt) {
                        if (controller()) other.putInt("HEIGHT_KEY", height);
                    }
                    void wrongType(CompoundTag nbt) {
                        if (controller()) nbt.putLong("HEIGHT_KEY", height);
                    }
                    void duplicate(CompoundTag nbt) {
                        if (controller()) {
                            nbt.putInt("HEIGHT_KEY", height);
                            nbt.putInt("HEIGHT_KEY", 0);
                        }
                    }
                    void replacedArgument(CompoundTag nbt) {
                        nbt = other;
                        if (controller()) nbt.putInt("HEIGHT_KEY", height);
                    }
                    void wrongKey(CompoundTag nbt) {
                        if (controller()) nbt.putInt("Depth", height);
                    }
                }""".replace("HEIGHT_KEY", key),
        })
        jar = self.root / f"{label}.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"testmod"}')
            z.writestr(self.owner + ".class", (self.root / (self.owner + ".class")).read_bytes())
        return jar

    def contract(self, write="save", field="height", **kwargs):
        rules = dict(name=field, missing="required", **kwargs)
        selected = dict(owner=self.owner, read=["load", self.signature], write=[write, self.signature],
                        map="HashMap", fields={field: rules}, guard="controller")
        if field == "seed":
            selected.pop("guard")
            rules["missing"] = "zero"
        return selected

    @staticmethod
    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def test_paired_scalar_load_and_save_use_one_typed_original_tag(self):
        jar = self.fixture_jar("scalar")
        profile = dict(owner=self.owner, read=["readScalar", self.signature], write=["writeScalar", self.signature],
                       scalar_codec="I", map="HashMap", fields={"measure": {"name": "charge", "missing": "zero"}})
        def source(rule):
            chosen = port_blocks.select_saved_fields(jar, rule, expected=self.sha(jar))
            return port_blocks.saved_module(chosen, rule)
        module = source(profile)
        self.assertIn(b'nbt.get("Measure")', module)
        self.assertIn(b'nbt.insert("Measure".into(), Value::Int(self.charge))', module)
        wide = "(JDLnet/minecraft/nbt/CompoundTag;)V"
        self.assertEqual(source(dict(profile, read=["readAfterDouble", wide],
                                     write=["writeAfterDouble", wide])), module)
        for side, name in (("read", "wrongScalarTag"), ("read", "discardScalar"), ("write", "changedScalar"),
                           ("write", "branchScalar"), ("write", "computedScalar"), ("write", "duplicateScalar"),
                           ("write", "overwriteScalar"), ("read", "clobberScalar")):
            with self.subTest(side=side, name=name), self.assertRaises(ValueError):
                source(dict(profile, **{side: [name, self.signature]}))
        with self.assertRaises(ValueError):
            source(dict(profile, scalar_codec="J"))

    def test_required_saved_field_owner_refuses_active_class_shadow(self):
        jar = self.fixture_jar("shadow")
        profile = self.contract()
        with port_factory_receivers.reuse_class_tables():
            original = port_blocks.select_saved_fields(jar, profile, expected=self.sha(jar))
            self.assertEqual(original["height"]["key"], "Height")
            with zipfile.ZipFile(jar, "a") as archive:
                name = self.owner + ".class"
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.writestr("META-INF/versions/21/" + name, archive.read(name))
            # The newly pinned outer digest is legitimate, but even a previous
            # parsed method table cannot authorize an effective class shadow.
            with self.assertRaisesRegex(ValueError, "version-specific"):
                port_blocks.select_saved_fields(jar, profile, expected=self.sha(jar))

    def test_exact_class_table_reuse_preserves_mode_identity_and_mutation_boundary(self):
        jar = self.fixture_jar("repeat-reader")
        nested = self.owner + "$Mode"
        with zipfile.ZipFile(jar, "a") as archive:
            archive.write(self.root / (nested + ".class"), nested + ".class")
        release = Release(jar, normalize=False)
        method = self.owner, "readScalar", self.signature

        def require(mode, owners=None):
            with zipfile.ZipFile(jar) as archive:
                index = port_factory_receivers.ClassIndex(archive, release.hashes, {mode: "<type>"})
                index.require(owners if owners is not None else [self.owner])
                return index.tables[mode]

        with patch.object(port_factory_receivers, "method_groups",
                          wraps=port_factory_receivers.method_groups) as reads:
            with port_factory_receivers.reuse_class_tables():
                require("--tables", [nested])
                self.assertEqual(reads.call_count, 1)
                first = require("--tables", [nested, self.owner])
                # The second alphabetic owner was a hit and the first a miss.
                # The actual output still matches the all-fresh owner order.
                self.assertEqual(list(dict.fromkeys(key[0] for key in first)), [self.owner, nested])
                body = first[method].copy()
                self.assertEqual(reads.call_count, 2)
                first[method].append(("INVENTED",))
                first.clear()
                second = require("--tables")
                self.assertEqual(second[method], body)
                self.assertEqual(reads.call_count, 2)
                typed = require("--typed-tables")
                self.assertIn(method, typed)
                self.assertEqual(reads.call_count, 3)
            self.assertEqual(require("--tables")[method], body)
            self.assertEqual(reads.call_count, 4)

    def test_registrate_lazy_dialects_share_verified_class_table_without_collapsing_modes(self):
        from port_registrate import release_methods

        jar = self.fixture_jar("registrate-reader")
        release = Release(jar, normalize=False)
        method = self.owner, "readScalar", self.signature
        absent = self.owner, "absentMethod", "()V"
        with patch.object(port_factory_receivers, "method_groups",
                          wraps=port_factory_receivers.method_groups) as reads:
            with port_factory_receivers.reuse_class_tables(), zipfile.ZipFile(jar) as archive:
                direct = port_factory_receivers.ClassIndex(archive, release.hashes, {"--tables": "<type>"})
                direct.require([self.owner])
                expected = direct.tables["--tables"][method].copy()
                self.assertEqual(reads.call_count, 1)
                lazy = release_methods(release, archive)
                self.assertEqual(lazy.get(method), expected)
                self.assertEqual(reads.call_count, 1)
                lazy[method].append(("INVENTED",))
                again = release_methods(release, archive)
                self.assertEqual(again.get(method), expected)
                self.assertEqual(reads.call_count, 1)
                typed = release_methods(release, archive, lambda _: "--typed-tables")
                self.assertIsNotNone(typed.get(method))
                self.assertEqual(reads.call_count, 2)
                direct_typed = port_factory_receivers.ClassIndex(archive, release.hashes,
                                                                {"--typed-tables": "<type>"})
                direct_typed.require([self.owner])
                self.assertEqual(reads.call_count, 2)
                compact = release_methods(release, archive, None)
                self.assertEqual(compact.get(absent, "fallback"), "fallback")
                self.assertEqual(reads.call_count, 3)
                compact_again = release_methods(release, archive, None)
                self.assertEqual(compact_again.get(absent, "fallback"), "fallback")
                self.assertEqual(reads.call_count, 3)
                with self.assertRaisesRegex(ValueError, "missing release-local"):
                    lazy.get(("trial/Missing", "method", "()V"))
                self.assertEqual(reads.call_count, 3)

    def test_registrate_lazy_reader_cannot_reuse_a_shadowed_owner(self):
        from port_registrate import release_methods

        jar = self.fixture_jar("registrate-shadow")
        release = Release(jar, normalize=False)
        method = self.owner, "readScalar", self.signature
        with port_factory_receivers.reuse_class_tables():
            with zipfile.ZipFile(jar) as archive:
                self.assertIsNotNone(release_methods(release, archive).get(method))
            with zipfile.ZipFile(jar, "a") as archive:
                archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
                archive.write(self.root / (self.owner + ".class"),
                              "META-INF/versions/25/" + self.owner + ".class")
            updated = Release(jar, normalize=False)
            with zipfile.ZipFile(jar) as archive, self.assertRaisesRegex(ValueError, "version-specific"):
                release_methods(updated, archive).get(method)

    def test_optional_input_requires_an_unmodified_boxed_value(self):
        jar = self.fixture_jar("optional")
        read = "(Ltrial/Machine;Lnet/minecraft/world/level/storage/ValueInput;)V"
        write = "(Lnet/minecraft/world/level/storage/ValueOutput;J)V"
        rule = dict(owner=self.owner, read=["optional", read], write=["store", write], scalar_codec="J", map="HashMap",
                    fields={"measure": {"name": "charge", "missing": "required"}})
        selected = port_blocks.select_saved_fields(jar, rule, expected=self.sha(jar))
        self.assertEqual((selected["charge"]["key"], selected["charge"]["kind"]), ("Stored", "J"))
        with self.assertRaisesRegex(ValueError, "callback"):
            port_blocks.select_saved_fields(jar, dict(rule, read=["adjusted", read]), expected=self.sha(jar))
        with self.assertRaisesRegex(ValueError, "execution action"):
            port_blocks.select_saved_fields(jar, dict(rule, read=["probe", read],
                scalar_action=["trial/Machine$Mode", "EXECUTE"]), expected=self.sha(jar))

    def test_named_profiles_preserve_base_codec_and_reject_nested_policy(self):
        jar = self.fixture_jar("profile")
        base = self.contract()
        options = dict(base, profiles={"cloud": self.contract(field="seed", expose_key=True)})
        digest = self.sha(jar)
        original = port_blocks.saved_module(port_blocks.select_saved_fields(jar, base, expected=digest), base)
        selected = port_blocks.select_saved_fields(jar, options, expected=digest)
        combined = port_blocks.saved_module(selected, options)
        self.assertTrue(combined.startswith(original))
        self.assertIn(b'pub(crate) mod cloud {', combined)
        self.assertIn(b'pub(crate) const SEED_KEY: &str = "Seed";', combined)
        self.assertIn(b'pub(crate) seed: i64', combined)
        for profiles in ({"match": base}, {"nested": options}):
            with self.assertRaises(ValueError):
                port_blocks.select_saved_fields(jar, dict(base, profiles=profiles), expected=digest)

    def test_paired_typed_field_adoption_and_release_key_migration_guard(self):
        jar = self.fixture_jar("original")
        policy = self.contract(setter=True)
        policy["fields"]["window"] = {"name": "window", "missing": "zero"}
        selection = port_blocks.select_saved_fields(jar, policy, expected=self.sha(jar))
        self.assertEqual([(name, row["key"], row["kind"]) for name, row in selection.items()],
                         [("height", "Height", "I"), ("window", "Window", "Z")])
        rust = port_blocks.saved_module(selection, policy)
        self.assertIn(b"return None", rust)
        self.assertIn(b'nbt.get("Window"), Some(Value::Byte(1))', rust)
        self.assertIn(b'fn set_height(nbt: &mut HashMap<String, Value>, value: i32)', rust)
        port = self.root / "mods/testmod"
        output = port / port_blocks.SAVED_FIELDS
        output.parent.mkdir(parents=True)
        output.write_bytes(rust)
        (port / "Cargo.toml").write_text('[package]\nname="testmod"\n')
        (port / "persisted-rules.json").write_text(json.dumps(policy))
        original = dict(jar=str(jar), sha256=self.sha(jar), port=str(port))
        _, pending, lock = port_modules.prepare(port, original, None, {"persisted"})
        self.assertEqual(lock["modules"]["persisted"]["sha256"], self.sha(output))
        for path, raw in pending.items():
            path.write_bytes(raw)
        renamed = self.fixture_jar("renamed", "Height2")
        with self.assertRaisesRegex(ValueError, "review changed saved-field keys or types"):
            port_modules.prepare(port, dict(original, jar=str(renamed), sha256=self.sha(renamed)),
                                 original, set())
        self.assertEqual(output.read_bytes(), rust)

    def test_opaque_recipes_do_not_generate_fields_from_name_only(self):
        jar = self.fixture_jar("control")
        for reader in ("inverted", "nested", "wrongReceiver", "wrongType",
                       "duplicate", "replacedArgument", "wrongKey"):
            with self.subTest(reader=reader), self.assertRaises(ValueError):
                port_blocks.select_saved_fields(jar, self.contract(reader), expected=self.sha(jar))
        guardless = self.contract()
        guardless.pop("guard")
        with self.assertRaisesRegex(ValueError, "scope"):
            port_blocks.select_saved_fields(jar, guardless, expected=self.sha(jar))
        unguarded = self.contract(field="seed", access="take")
        selection = port_blocks.select_saved_fields(jar, unguarded, expected=self.sha(jar))
        self.assertIn(b'Some(Value::Long(value)) => value', port_blocks.saved_module(selection, unguarded))
        self.assertIn(b'nbt.remove("Seed")', port_blocks.saved_module(selection, unguarded))
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_blocks.select_saved_fields(jar, unguarded, expected="0" * 64)

    def test_loaded_private_reader_requires_same_tag_and_unconditional_tail_call(self):
        jar = self.fixture_jar("delegation")
        seed = self.contract(field="seed")
        seed["read"] = ["forwarding", self.signature]
        seed["read_via"] = "ownRead"
        digest = self.sha(jar)
        self.assertEqual(port_blocks.select_saved_fields(jar, seed, expected=digest)["seed"]["key"], "Seed")
        for caller, target in (("replaceTag", "ownRead"), ("branchOver", "ownRead"), ("overridable", "publicRead")):
            with self.subTest(caller=caller), self.assertRaisesRegex(ValueError, "unproved private"):
                port_blocks.select_saved_fields(jar, dict(seed, read=[caller, self.signature],
                                                         read_via=target), expected=digest)
