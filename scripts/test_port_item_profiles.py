"""Keep provider-proven subclass behavior separate from opaque item factories."""

import hashlib
import unittest
import zipfile
from types import SimpleNamespace

import port_effects
import port_food
import port_item_profiles as profile
import port_items
from port_classfile import constructor
from port_test_fixture import JavaFixture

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

    def test_numeric_versioned_drink_parent_and_child_require_review(self):
        sibling = "example/library/OtherDrink"
        source = rows() | {(sibling, *key[1:]): body for key, body in rows().items()}
        hashes = HASHES | {("class", sibling + ".class"): "other"}
        expected = {name: profile.DrinkProfile(frozenset({DESC}), 36) for name in (OWNER, sibling)}
        self.assertEqual(profile.reviewed(source, hashes), expected)
        providers = port_effects.Providers()
        providers.drinks = dict(expected)

        def consume(extra):
            return port_effects.drink_bindings(providers, SimpleNamespace(hashes=extra))

        unrelated = {("class", "META-INF/versions/21/example/library/Unrelated.class"): "fixture",
                     ("class", f"META-INF/versions/21x/{OWNER}.class"): "fixture",
                     ("class", f"META-INF/versions/review/{profile.CONSUMABLE}.class"): "fixture",
                     ("other", f"META-INF/versions/21/{sibling}.class"): "fixture",
                     ("class", f"META-INF/versions/21/{OWNER}$Nested.class"): "fixture"}
        self.assertEqual(profile.reviewed(source, hashes | unrelated), expected)
        self.assertEqual(consume(unrelated), expected)
        for owner, survivor in ((profile.CONSUMABLE, {}), (OWNER, {sibling: expected[sibling]}),
                                (sibling, {OWNER: expected[OWNER]})):
            for version in ("21", "01", "0"):
                with self.subTest(owner=owner, version=version):
                    shadow = {("class", f"META-INF/versions/{version}/{owner}.class"): "fixture"}
                    self.assertEqual(profile.reviewed(source, hashes | shadow), survivor)
                    self.assertEqual(consume(shadow), survivor)
        self.assertEqual(source, rows() | {(sibling, *key[1:]): body for key, body in rows().items()})
        self.assertEqual(providers.drinks, expected)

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


class ReleasedDrinkTimelineTest(unittest.TestCase):
    def test_declared_legacy_and_named_profiles_are_literal_and_not_a_finish_contract(self):
        base = "example/ItemDrinkBase"
        item = "example/DrinkSubclass"
        anim = [("INSTANCE",), ("GETSTATIC", profile.USE_ANIM, "DRINK", f"L{profile.USE_ANIM};"),
                ("ARETURN",)]
        duration = [("INSTANCE",), ("INT", "40"), ("IRETURN",)]
        for duration_key, animation_key in [(profile.DURATION, profile.ANIMATION), (
            ("m_8105_", f"({profile.STACK})I"),
            ("m_6164_", profile.ANIMATION[1]),
        )]:
            methods = {
                (base, "<type>", profile.ITEM): [],
                (item, "<type>", base): [],
                (base, *duration_key): duration,
                (base, *animation_key): anim,
                # An independently ported finish or use need not be literal.
                (item, "finishUsingItem", "()V"): [("INSTANCE",), ("RETURN",)],
            }
            with self.subTest(duration=duration_key):
                self.assertEqual(profile.release_drink_timing(methods, item, base), 40)
                self.assertEqual(profile.release_drink_timing(methods, base, base), 40)
                for masked in [
                    {**methods, (item, *duration_key): duration},
                    {**methods, (base, *duration_key): [("INSTANCE",), ("INT", "0"), ("IRETURN",)]},
                    {**methods, (base, *animation_key): [("INSTANCE",), ("ARETURN",)]},
                ]:
                    with self.assertRaises(ValueError):
                        profile.release_drink_timing(masked, item, base)


class RegisteredFireProperties(unittest.TestCase):
    def test_deferred_callback_must_reach_the_same_properties_object(self):
        props = "L" + profile.PROPS + ";"
        op = "Ljava/util/function/UnaryOperator;"
        klass = "test/Portable"
        fn = ("LAMBDA","apply","()"+op,"VIRTUAL",profile.PROPS,"fireResistant","()"+props)
        ctor = ("INVOKESPECIAL",klass,"<init>",f"({op}{props})V")
        allocate = [("STATIC",),("NEW",klass),("DUP",),fn,profile.load(0),ctor,("ARETURN",)]
        apply = ("INVOKEINTERFACE","java/util/function/UnaryOperator","apply","(Ljava/lang/Object;)Ljava/lang/Object;")
        body = [("INSTANCE",),profile.load(0),profile.load(1),profile.load(2),("INT","1"),
                ("INVOKEVIRTUAL",profile.PROPS,"stacksTo","(I)"+props),apply,("CHECKCAST",profile.PROPS),
                ("INVOKESPECIAL",profile.ITEM,"<init>",f"({props})V"),("RETURN",)]
        def check(factory, code):
            return profile.applied_fire_operator({ctor[1:]:code},factory,props)
        self.assertTrue(check(allocate, body))
        for changed in [body[:6]+body[7:], [*body[:4],profile.load(2),*body[4:]],
                        [*body[:4],("INVOKESTATIC","test/Other","replace",f"({props}){props}"),*body[4:]],
                        [*body[:6],apply,("CHECKCAST","test/Other"),*body[8:]],
                        [*body[:8],profile.load(2),*body[8:]]]:
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                check(allocate, changed)
        for inserted in [[("POP",)], [("GETSTATIC","test/Flags","other",props)], [("IFEQ","2")]]:
            with self.subTest(inserted=inserted), self.assertRaises(ValueError):
                check(allocate[:3]+inserted+allocate[3:], body)

    def test_fire_setter_is_on_the_literal_chain_not_a_label(self):
        p = "L" + profile.PROPS + ";"
        for name in ["fireResistant", "m_41486_"]:
            self.assertEqual(profile.component_properties([("INVOKEVIRTUAL",profile.PROPS,name,"()"+p)],None),
                             (None,True))
        self.assertEqual(profile.component_properties([],None), (None,False))
        with self.assertRaises(ValueError):
            profile.component_properties([("INVOKESTATIC","named/netherite","fireResistant","()"+p)],None)


class RegisteredToolProperties(unittest.TestCase):
    def operation(self, name, arg):
        p = profile.PROPS
        return [("INT", str(arg)), ("INVOKEVIRTUAL", p, name, f"(I)L{p};")]

    def test_default_only_uses_fresh_unspecified_durability(self):
        first = self.operation("m_41499_", 5)
        explicit = self.operation("m_41503_", 99)
        self.assertEqual(profile.tool_properties(first, None), 5)
        self.assertEqual(profile.tool_properties(first, 8), 8)
        self.assertEqual(profile.tool_properties(first + explicit, None), 99)
        self.assertEqual(profile.tool_properties(explicit + first, None), 99)

    def test_never_truncates_or_flattens_a_computed_property(self):
        for n in (0, -1, 65536, 2**31 - 1):
            with self.assertRaises(ValueError):
                profile.tool_properties(self.operation("durability", n), None)
        for ops in ([("IFNULL", "12")], self.operation("stacksTo", 4),
                    self.operation("unknown", 8),
                    [("LOAD", "3"), *self.operation("durability", 8)[1:]]):
            with self.assertRaises(ValueError):
                profile.tool_properties(ops, None)


class ForwardedToolConstructor(unittest.TestCase):
    def test_durability_and_foil_have_distinct_parameter_sources(self):
        p = profile.PROPS
        tool = "example/Tool"
        base = "example/NativeItem"
        lam = ("LAMBDA", "apply", "()Ljava/util/function/Function;", "STATIC", "example/Registration",
               "make", f"(L{p};)L{base};")
        init = (tool, "<init>", f"(L{p};IZ)V")
        foil = (tool, "isFoil", "(Lnet/minecraft/world/item/ItemStack;)Z")
        # Same number in BOTH variants. The flag, not the amount, owns foil.
        factory = [("STATIC",), ("NEW",tool), ("DUP",), profile.load(0), ("INT","32"), ("INT","0"),
                   ("INVOKESPECIAL",*init), ("ARETURN",)]
        constructor = [("INSTANCE",), profile.load(0), profile.load(1), profile.load(2),
                       ("INVOKEVIRTUAL",p,"durability",f"(I)L{p};"),
                       ("INVOKESPECIAL",base,"<init>",f"(L{p};)V"), profile.load(0), profile.load(3),
                       ("PUTFIELD",tool,"shiny","Z"), ("RETURN",)]
        methods = {lam[-3:]:factory, init:constructor,
                   foil:[("INSTANCE",),profile.load(0),("GETFIELD",tool,"shiny","Z"),("IRETURN",)]}
        self.assertEqual(profile.deferred_wear(methods,lam,base), (32,False))
        factory[5] = ("INT","1")
        self.assertEqual(profile.deferred_wear(methods,lam,base), (32,True))
        methods[foil][2] = ("GETFIELD",tool,"different","Z")
        with self.assertRaises(ValueError):
            profile.deferred_wear(methods,lam,base)
        methods[foil][2] = ("GETFIELD",tool,"shiny","Z")
        constructor[3] = profile.load(3)
        with self.assertRaises(ValueError):
            profile.deferred_wear(methods,lam,base)


class ConditionalToolRegistration(unittest.TestCase):
    def test_skip_reenter_and_switch_into_a_factory(self):
        code = [("STATIC",)] * 12
        for pos, op in [(0, ("IFEQ","6")), (10, ("GOTO","0")), (1, ("TABLESWITCH","0","7","4"))]:
            candidate = code.copy()
            candidate[pos] = op
            self.assertTrue(profile.conditional_registration(candidate, 3, 6))
        code[7] = ("IFNE","11")
        self.assertFalse(profile.conditional_registration(code, 3, 6))


class EnchantmentValue(unittest.TestCase):
    def test_released_constant_keeps_the_actual_returned_value(self):
        key = ("example/Tool", "getEnchantmentValue", "()I")
        ops = [("INSTANCE",), ("INT", "7"), ("IRETURN",)]
        self.assertEqual(profile.enchantability_value({key: ops}, key[0]), 7)
        self.assertEqual(profile.enchantability_value({(key[0], "m_6473_", "()I"): ops}, key[0]), 7)
        for candidate in ([*ops[:1], ("INT", "-1"), *ops[2:]],
                          [*ops[:2], ("POP",), ("INT", "1"), *ops[2:]]):
            self.assertIsNone(profile.enchantability_value({key: candidate}, key[0]))

    def test_default_item_delegate_must_read_the_same_nullable_field_twice(self):
        owner, variant = "example/Tool", "example/ToolType"
        outer = (owner, "type", f"L{variant};")
        target = (variant, "basis", f"L{profile.ITEM};")
        receiver = [profile.load(0), ("GETFIELD", *outer), ("GETFIELD", *target)]
        ops = [("INSTANCE",), *receiver, ("IFNULL", "9"), *receiver,
               ("INVOKEVIRTUAL", profile.ITEM, "getEnchantmentValue", "()I"),
               ("GOTO", "10"), ("INT", "0"), ("IRETURN",)]
        key = (owner, "getEnchantmentValue", "()I")
        self.assertEqual(profile.enchantability_value({key: ops}, owner), (outer, target))
        changed = ops.copy()
        changed[7] = ("GETFIELD", target[0], "other_basis", target[2])
        self.assertIsNone(profile.enchantability_value({key: changed}, owner))
        changed = ops.copy()
        changed[4] = ("IFNULL", "8")
        self.assertIsNone(profile.enchantability_value({key: changed}, owner))

    def test_named_enchantment_addition_keeps_the_parent_fallback(self):
        owner = "example/Tool"
        parent = "example/Parent"
        holder = "net/minecraft/core/Holder"
        rk = "Lnet/minecraft/resources/ResourceKey;"
        desc = f"({profile.STACK}L{holder};)Z"
        method = (owner, "supportsEnchantment", desc)
        code = [
            ("INSTANCE",), profile.load(2),
            ("GETSTATIC", "net/minecraft/world/item/enchantment/Enchantments", "PIERCING", rk),
            ("INVOKEINTERFACE", holder, "is", f"({rk})Z"),
            ("IFEQ", "6"), ("INT", "1"), ("IRETURN",),
            profile.load(0), profile.load(1), profile.load(2),
            ("INVOKESPECIAL", parent, "supportsEnchantment", desc), ("IRETURN",),
        ]
        methods = {(owner, "<type>", parent): [], method: code}
        self.assertEqual(profile.enchantment_additions(methods, owner), ("minecraft:piercing",))
        methods[method] = [*code[:5], ("INT", "0"), *code[6:]]
        self.assertIsNone(profile.enchantment_additions(methods, owner))


class RepairSelectors(unittest.TestCase):
    def test_direct_release_holder_is_not_a_replaceable_tag(self):
        from port_food_predicates import ITEM, IS_ITEM, REPAIR_SIGNATURE, item_repair_operand
        owner, holder, n = "example/Items", "example/Holder", "isValidRepairItem"
        field = (owner, "MATERIAL", "L"+holder+";")
        prefix = [("INSTANCE",), ("LOAD","2"), ("GETSTATIC",*field),
                  ("INVOKEVIRTUAL",holder,"get","()Ljava/lang/Object;"),("CHECKCAST",ITEM),
                  sorted(IS_ITEM)[0]]
        sources = {field: "example:metal"}
        self.assertEqual(item_repair_operand(prefix+[("IRETURN",)], n, sources), "example:metal")
        fallback = [("IFNE","11"),("LOAD","0"),("LOAD","1"),("LOAD","2"),
                    ("INVOKESPECIAL",ITEM,n,REPAIR_SIGNATURE),("IFEQ","13"),("INT","1"),
                    ("GOTO","14"),("INT","0"),("IRETURN",)]
        self.assertEqual(item_repair_operand(prefix+fallback,n,sources), "example:metal")
        for bad in [prefix[:1]+[("LOAD","1")]+prefix[2:]+fallback,
                    prefix+fallback[:4]+[("INVOKESPECIAL",ITEM+"Shield",n,REPAIR_SIGNATURE)]+fallback[5:],
                    prefix+[("IFNE","13")]+fallback[1:]]:
            self.assertIsNone(item_repair_operand(bad,n,sources))
        self.assertIsNone(item_repair_operand(prefix+[("IRETURN",)],n,{}))

    def test_live_tag_must_match_both_original_lookup_and_consume(self):
        from port_food_predicates import FABRIC_FIELDS, FABRIC_STACK, FABRIC_TEST, released_held_pair
        fields={v:("GETSTATIC",*k) for k,v in FABRIC_FIELDS.items()}
        load=("LOAD","4")
        owner="example/Vehicle"; desc="(Lnet/minecraft/class_1657;)Z"; fn="lambda$repair$0"
        search=("INVOKEVIRTUAL","net/minecraft/class_1661","method_43256","(Ljava/util/function/Predicate;)Z")
        get=("INVOKEVIRTUAL","net/minecraft/class_1657","method_6047",f"()L{FABRIC_STACK};")
        callback=("LAMBDA","test","()Ljava/util/function/Predicate;","STATIC",owner,fn,f"(L{FABRIC_STACK};)Z")
        shrink = ("INVOKEVIRTUAL", FABRIC_STACK, "method_7934", "(I)V")
        body=[("INSTANCE",),("LOAD","1"),get,fields["minecraft:iron_nugget"],FABRIC_TEST[False],("IFEQ","22"),
              ("LOAD","1"),callback,search,("IFEQ","22"),("LOAD","1"),get,("INT","1"),shrink,
              load,fields["#minecraft:planks"],FABRIC_TEST[True],("IFEQ","20"),
              load,("INT","1"),shrink,("INT","1"),("IRETURN",),("INT","0"),("IRETURN",)]
        method=(owner,"repair",desc); key=callback[4:]
        methods={method:body,key:[("STATIC",),("LOAD","0"),fields["#minecraft:planks"],FABRIC_TEST[True],("IRETURN",)]}
        self.assertEqual(released_held_pair(methods,*method),("minecraft:iron_nugget","#minecraft:planks"))
        modified=dict(methods)
        modified[key]=[("STATIC",),("LOAD","0"),fields["minecraft:string"],FABRIC_TEST[False],("IRETURN",)]
        with self.assertRaises(ValueError):
            released_held_pair(modified,*method)
        modified=dict(methods)
        modified[method]=[("INT","2") if op==("INT","1") else op for op in body]
        with self.assertRaises(ValueError):
            released_held_pair(modified,*method)


class ReleasedArmorArrays(unittest.TestCase):
    def test_primitive_and_boxed_slots_preserve_the_encoded_order(self):
        ints = [("INT", "4"), ("NEWARRAY",)]
        boxed = [("INT", "4"), ("ANEWARRAY", "java/lang/Integer")]
        for slot, value in enumerate((2, 5, 8, 3)):
            prefix = [("DUP",), ("INT", str(slot)), ("INT", str(value))]
            ints.extend([*prefix, ("IASTORE",)])
            boxed.extend([*prefix,
                          ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
                          ("AASTORE",)])
        sentinel = ("STRING", "next operand")
        for array in (ints, boxed, [boxed[0], ("ARRAY", "java/lang/Integer"), *boxed[2:]]):
            self.assertEqual(profile.literal_armor_array([*array, sentinel]),
                             ((2, 5, 8, 3), [sentinel]))

    def test_unknown_element_source_and_sparse_or_duplicate_slots_stay_unported(self):
        base = [("INT", "4"), ("NEWARRAY",)]
        for slot in range(4):
            base.extend([("DUP",), ("INT", str(slot)), ("INT", str(slot + 1)), ("IASTORE",)])
        for at, bad in [
            (0, ("INT", "6")), (3, ("INT", "3")), (4, ("GETSTATIC", "demo/Tier", "VALUE", "I")),
            (5, ("AASTORE",)), (7, ("INT", "0")), (8, ("INT", "65536")),
        ]:
            code = base.copy()
            code[at] = bad
            with self.subTest(operand=bad), self.assertRaisesRegex(ValueError, "literal armor"):
                profile.literal_armor_array(code)
    def test_armor_color_is_a_literal_vanilla_operand_not_a_custom_factory(self):
        dye = "net/minecraft/world/item/DyeColor"
        color = "net/minecraft/world/level/material/MapColor"
        literal = [("GETSTATIC", dye, "WHITE", f"L{dye};"),
                   ("INVOKEVIRTUAL", dye, "getMapColor", f"()L{color};"),
                   ("GETFIELD", color, "col", "I")]
        self.assertTrue(profile.armor_color_operand(literal))
        self.assertFalse(profile.armor_color_operand([(literal[0][0], "custom/Dye", *literal[0][2:]), *literal[1:]]))
        self.assertFalse(profile.armor_color_operand([literal[0], literal[-1]]))


class ReleasedItemActionWear(JavaFixture):
    def fixture(self):
        self.compile_fixture({
            "net/minecraft/world/item/Item": """public class Item {
                public static class Properties {}
                public Item() {}
                public Item(Properties props) {}
            }""",
            "net/minecraft/world/item/ItemCooldowns": """
                public class ItemCooldowns { public void addCooldown(Item item, int ticks) {} }""",
            "net/minecraft/world/item/context/UseOnContext": """
                import net.minecraft.world.entity.player.Player;
                public class UseOnContext { public Player getPlayer() { return null; } }""",
            "net/minecraft/world/item/ItemStack": """
                import java.util.function.Consumer;
                import net.minecraft.world.entity.*;
                public class ItemStack {
                    public <T extends LivingEntity> void hurtAndBreak(int amount, T owner, Consumer<T> callback) {}
                    public void hurtAndBreak(int amount, LivingEntity owner, EquipmentSlot slot) {}
                }""",
            "net/minecraft/world/entity/EquipmentSlot": "public enum EquipmentSlot { MAINHAND, OFFHAND }",
            "net/minecraft/world/InteractionHand": "public enum InteractionHand { MAIN_HAND, OFF_HAND }",
            "net/minecraft/world/entity/LivingEntity": """
                import net.minecraft.world.InteractionHand;
                public class LivingEntity {
                    public InteractionHand getUsedItemHand() { return InteractionHand.MAIN_HAND; }
                    public void broadcastBreakEvent(InteractionHand hand) {}
                    public static EquipmentSlot getSlotForHand(InteractionHand hand) { return EquipmentSlot.MAINHAND; }
                }""",
            "net/minecraft/world/entity/player/Player": """
                import net.minecraft.world.entity.LivingEntity;
                import net.minecraft.world.item.ItemStack;
                import net.minecraft.world.InteractionHand;
                public class Player extends LivingEntity {
                    public ItemStack getItemInHand(InteractionHand hand) { return null; }
                    public net.minecraft.world.item.ItemCooldowns getCooldowns() { return null; }
                }""",
            "net/minecraft/world/level/Level": "public class Level {}",
            "net/minecraft/core/BlockPos": "public class BlockPos {}",
            "net/minecraft/world/phys/BlockHitResult": "public class BlockHitResult {}",
            "net/minecraftforge/registries/IForgeRegistry": "public interface IForgeRegistry<T> {}",
            "net/minecraftforge/registries/ForgeRegistries": """
                import net.minecraft.world.item.Item;
                public class ForgeRegistries { public static final IForgeRegistry<Item> ITEMS = null; }
            """,
            "net/minecraftforge/registries/RegistryObject": "public class RegistryObject<T> {}",
            "net/minecraftforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(IForgeRegistry<T> registry, String namespace) {
                        return new DeferredRegister<>();
                    }
                    public <I extends T> RegistryObject<I> register(String name, Supplier<? extends I> factory) {
                        return new RegistryObject<>();
                    }
                }""",
            "trial/Registry": """
                import net.minecraft.world.item.Item;
                import net.minecraftforge.registries.*;
                public class Registry {
                    static final DeferredRegister<Item> ITEMS = DeferredRegister.create(ForgeRegistries.ITEMS, "trial");
                    static final RegistryObject<Item> ROD = ITEMS.register("rod", () -> new Rod());
                    static final RegistryObject<Item> OTHER = ITEMS.register("other", () -> new Item());
                }""",
            "trial/Rod": """
                import net.minecraft.world.*;
                import net.minecraft.world.item.*;
                import net.minecraft.world.item.context.UseOnContext;
                import net.minecraft.world.level.Level;
                import net.minecraft.world.entity.LivingEntity;
                import net.minecraft.world.entity.player.Player;
                public class Rod extends Item {
                    void context(UseOnContext context, Player fallback, boolean branch) {
                        Player recipient = context.getPlayer();
                        recipient.getCooldowns().addCooldown(this, 20);
                    }
                    void contextBypass(UseOnContext context, Player fallback, boolean branch) {
                        if (branch) fallback = context.getPlayer();
                        fallback.getCooldowns().addCooldown(this, 20);
                    }
                    void use(Level level, Player player, InteractionHand hand) {
                        ItemStack stack = player.getItemInHand(hand);
                        stack.hurtAndBreak(1, player, p -> p.broadcastBreakEvent(hand));
                    }
                    void two(Level level, Player player, InteractionHand hand) {
                        ItemStack stack = player.getItemInHand(hand);
                        ItemStack other = player.getItemInHand(hand == InteractionHand.MAIN_HAND
                            ? InteractionHand.OFF_HAND : InteractionHand.MAIN_HAND);
                        stack.hurtAndBreak(2, player, p -> p.broadcastBreakEvent(hand));
                        other.hurtAndBreak(2, player, p -> p.broadcastBreakEvent(hand));
                    }
                    void unequal(Level level, Player player, InteractionHand hand) {
                        ItemStack stack = player.getItemInHand(hand);
                        ItemStack other = player.getItemInHand(hand == InteractionHand.MAIN_HAND
                            ? InteractionHand.OFF_HAND : InteractionHand.MAIN_HAND);
                        stack.hurtAndBreak(2, player, p -> p.broadcastBreakEvent(hand));
                        other.hurtAndBreak(1, player, p -> p.broadcastBreakEvent(hand));
                    }
                    void wrong(Level level, Player player, InteractionHand hand) {
                        ItemStack stack = player.getItemInHand(hand);
                        ItemStack other = new ItemStack();
                        other.hurtAndBreak(1, player, p -> p.broadcastBreakEvent(hand));
                    }
                    void wrongActor(Level level, Player player, InteractionHand hand) {
                        ItemStack stack = player.getItemInHand(hand);
                        Player other = new Player();
                        stack.hurtAndBreak(1, other, p -> p.broadcastBreakEvent(hand));
                    }
                    void release(ItemStack stack, Level level, LivingEntity player, int elapsed) {
                        stack.hurtAndBreak(3, player, p -> p.broadcastBreakEvent(InteractionHand.MAIN_HAND));
                    }
                    void computed(ItemStack stack, Level level, LivingEntity player, int elapsed) {
                        stack.hurtAndBreak(elapsed, player, p -> p.broadcastBreakEvent(InteractionHand.MAIN_HAND));
                    }
                }""",
            "org/violetmoon/zeta/event/play/entity/player/ZRightClickBlock": """
                import net.minecraft.core.BlockPos;
                import net.minecraft.world.InteractionHand;
                import net.minecraft.world.entity.player.Player;
                import net.minecraft.world.phys.BlockHitResult;
                public interface ZRightClickBlock {
                    Player getPlayer();
                    InteractionHand getHand();
                    BlockPos getPos();
                    BlockHitResult getHitVec();
                }""",
            "trial/Harvest": """
                import org.violetmoon.zeta.event.play.entity.player.ZRightClickBlock;
                import net.minecraft.core.BlockPos;
                import net.minecraft.world.InteractionHand;
                import net.minecraft.world.entity.player.Player;
                import net.minecraft.world.phys.BlockHitResult;
                import net.minecraft.world.item.ItemStack;
                public class Harvest {
                    public void onClick(ZRightClickBlock event) {
                        click(event.getPlayer(), event.getHand(), event.getPos(), event.getHitVec());
                    }
                    public void wrongEvent(ZRightClickBlock event) {
                        click(event.getPlayer(), InteractionHand.MAIN_HAND, event.getPos(), event.getHitVec());
                    }
                    public static boolean click(Player player, InteractionHand hand, BlockPos pos, BlockHitResult hit) {
                        ItemStack stack = player.getItemInHand(hand);
                        stack.hurtAndBreak(4, player, Player.getSlotForHand(InteractionHand.MAIN_HAND));
                        return true;
                    }
                }""",
            "com/tterrag/registrate/util/nullness/NonNullFunction": """
                public interface NonNullFunction<T,R> { R apply(T value); }
            """,
            "com/tterrag/registrate/util/entry/ItemEntry": "public class ItemEntry<T> {}",
            "com/tterrag/registrate/builders/ItemBuilder": """
                import com.tterrag.registrate.util.entry.ItemEntry;
                public class ItemBuilder<T> {
                    public ItemEntry<T> register() { return null; }
                }""",
            "com/simibubi/create/foundation/data/CreateRegistrate": """
                import net.minecraft.world.item.Item;
                import com.tterrag.registrate.builders.ItemBuilder;
                import com.tterrag.registrate.util.nullness.NonNullFunction;
                public class CreateRegistrate {
                    public static CreateRegistrate create(String namespace) { return new CreateRegistrate(); }
                    public <T extends Item> ItemBuilder<T> item(String name, NonNullFunction<Item.Properties,T> factory) {
                        return null;
                    }
                }""",
            "com/simibubi/create/Create": """
                import com.simibubi.create.foundation.data.CreateRegistrate;
                public class Create {
                    static final CreateRegistrate REGISTRATE = CreateRegistrate.create("create");
                    public static CreateRegistrate registrate() { return REGISTRATE; }
                }""",
            "com/simibubi/create/AllItems": """
                import trial.Paper;
                import com.simibubi.create.foundation.data.CreateRegistrate;
                import com.tterrag.registrate.util.entry.ItemEntry;
                public class AllItems {
                    static final CreateRegistrate REG = Create.registrate();
                    static final ItemEntry<Paper> NORMAL = REG.item("normal", Paper::new).register();
                    static final ItemEntry<Paper> RED = REG.item("red", Paper::new).register();
                }""",
            "trial/Paper": """
                import net.minecraft.world.entity.LivingEntity;
                import net.minecraft.world.item.*;
                import net.minecraft.world.level.Level;
                public class Paper extends Item {
                    public Paper(Item.Properties props) { super(props); }
                    public ItemStack finishUsingItem(ItemStack stack, Level level, LivingEntity actor) {
                        stack.hurtAndBreak(3, actor, LivingEntity.getSlotForHand(actor.getUsedItemHand()));
                        return stack;
                    }
                    public int getUseDuration(ItemStack stack, LivingEntity actor) { return 32; }
                }""",
        })
        jar = self.root / "action-wear.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for owner in ("trial/Registry", "trial/Rod", "trial/Harvest", "trial/Paper",
                          "com/simibubi/create/Create", "com/simibubi/create/AllItems"):
                name = owner + ".class"
                archive.write(self.root / name, name)
        return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

    def test_actual_context_recipient_acquisition_must_dominate_the_cooldown(self):
        jar, digest = self.fixture()
        desc = "(Lnet/minecraft/world/item/context/UseOnContext;Lnet/minecraft/world/entity/player/Player;Z)V"
        row = dict(owner="trial/Rod", methods=["context"], desc=desc, recipient="context",
                   sites=1, form="literal")
        policy = dict(sha256=digest, profiles=dict(CONTEXT=row))
        self.assertIn(b"pub(crate) const CONTEXT: u32 = 20;",
                      profile.released_cooldown_module(jar, policy, digest))
        with self.assertRaisesRegex(ValueError, "recipient acquisition does not dominate"):
            profile.released_cooldown_module(jar, dict(policy, profiles=dict(
                CONTEXT=dict(row, methods=["contextBypass"]))), digest)

    def test_actual_factory_action_recipient_and_literal_cost(self):
        jar, digest = self.fixture()
        use = "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/InteractionHand;)V"
        release = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/LivingEntity;I)V"
        row = dict(owner="trial/Rod", methods=["use"], desc=use, form="consumer",
                   registration=dict(kind="forge", registry="trial/Registry",
                                     namespace="trial", items=["rod"]), receivers=dict(selected=1))

        def generate(groups):
            return profile.released_cooldown_module(jar, dict(sha256=digest, profiles={}, wear_profiles=groups), digest)

        two = dict(row, methods=["two"], receivers=dict(selected=1, opposite=1))
        argument = dict(row, methods=["release"], desc=release, receivers=dict(argument=1))
        actual = generate(dict(CAST=row, REEL=two, RELEASE=argument))
        for name, value in ((b"CAST", b"1"), (b"REEL", b"2"), (b"RELEASE", b"3")):
            self.assertIn(b"const " + name + b"_WEAR: i32 = " + value + b";", actual)
        for changed in (dict(row, methods=["wrong"]), dict(row, methods=["wrongActor"]),
                        dict(two, methods=["unequal"]), dict(argument, methods=["computed"]),
                        dict(row, registration=dict(row["registration"], items=["other"]))):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                generate(dict(REFUSE=changed))

    def test_original_event_forward_and_timed_registrate_item(self):
        jar, digest = self.fixture()
        click = "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/phys/BlockHitResult;)Z"
        finish = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/LivingEntity;)Lnet/minecraft/world/item/ItemStack;"
        harvest = dict(owner="trial/Harvest", methods=["click"], desc=click, form="main_slot",
                       registration=dict(kind="module_event", event="onClick"),
                       receivers=dict(selected=1), native_unsigned=True)
        paper = dict(owner="trial/Paper", methods=["finishUsingItem"], desc=finish, form="actor_slot",
                     registration=dict(kind="registrate", registry="com/simibubi/create/AllItems",
                                       namespace="create", items=["normal", "red"]),
                     receivers=dict(argument=1), duration=True)
        policy = dict(sha256=digest, profiles={}, wear_profiles=dict(HARVEST=harvest, PAPER=paper))
        actual = profile.released_cooldown_module(jar, policy, digest)
        for line in (b"HARVEST_WEAR: u32 = 4;", b"PAPER_WEAR: i32 = 3;", b"PAPER_USE_TICKS: u16 = 32;"):
            self.assertIn(line, actual)
        with self.assertRaises(ValueError):
            profile.released_cooldown_module(jar, dict(policy, wear_profiles=dict(
                HARVEST=dict(harvest, registration=dict(kind="module_event", event="wrongEvent")))), digest)
        with self.assertRaises(ValueError):
            profile.released_cooldown_module(jar, policy, "0" * 64)



class ReleasedLiteralStackOperands(JavaFixture):
    def test_literal_stack_chain_rejects_computed_repeated_or_foreign_setters(self):
        setter = ("INVOKEVIRTUAL", profile.PROPS, "stacksTo", f"(I)L{profile.PROPS};")
        actual = [("INT", "16"), setter]
        self.assertEqual(profile.literal_stack_operand(actual), 16)
        for changed in ([], [("INT", "0"), setter], [("INT", "100"), setter],
                        [("LOAD", "1"), setter], actual * 2,
                        [("INT", "16"), ("INVOKEVIRTUAL", "trial/Properties", "stacksTo", setter[-1])],
                        [("INT", "16"), setter, ("INVOKEVIRTUAL", profile.PROPS, "unknown", "()V")]):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                profile.literal_stack_operand(changed)

    def fixture(self):
        self.compile_fixture({
            "net/minecraft/world/item/Item": """public class Item {
                public static class Properties {
                    public Properties stacksTo(int size) { return this; }
                    public Properties m_41487_(int size) { return this; }
                    public Properties rarity(Rarity rarity) { return this; }
                }
                public Item(Properties props) {}
            }""",
            "net/minecraft/world/item/Rarity": "public enum Rarity { COMMON, UNCOMMON, RARE, EPIC }",
            "net/minecraftforge/registries/IForgeRegistry": "public interface IForgeRegistry<T> {}",
            "net/minecraftforge/registries/ForgeRegistries": """
                import net.minecraft.world.item.Item;
                public class ForgeRegistries { public static final IForgeRegistry<Item> ITEMS = null; }
            """,
            "net/minecraftforge/registries/RegistryObject": "public class RegistryObject<T> {}",
            "net/minecraftforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> create(IForgeRegistry<T> registry, String ns) {
                        return new DeferredRegister<>();
                    }
                    public <I extends T> RegistryObject<I> register(String id, Supplier<? extends I> factory) {
                        return new RegistryObject<>();
                    }
                }
            """,
            "trial/StackRegistry": """
                import net.minecraft.world.item.Item;
                import net.minecraft.world.item.Rarity;
                import net.minecraftforge.registries.*;
                public class StackRegistry {
                    private static final DeferredRegister<Item> ITEMS =
                        DeferredRegister.create(ForgeRegistries.ITEMS, "trial");
                    public static final RegistryObject<Item> BONE =
                        ITEMS.register("bone", () -> new Item(new Item.Properties().m_41487_(16)));
                    public static final RegistryObject<Item> TOY =
                        ITEMS.register("toy", () -> new Item(new Item.Properties().stacksTo(1).rarity(Rarity.UNCOMMON)));
                    public static final RegistryObject<Item> DEFAULT =
                        ITEMS.register("default", () -> new Item(new Item.Properties()));
                    public static final RegistryObject<Item> REPEATED =
                        ITEMS.register("repeated", () -> new Item(new Item.Properties().stacksTo(1).stacksTo(1)));
                    public static final RegistryObject<Item> COMPUTED =
                        ITEMS.register("computed", () -> new Item(new Item.Properties().stacksTo(value())));
                    private static int value() { return 16; }
                }
            """,
        })
        jar = self.root / "literal-stack.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"trial","version":"1"}')
            name = "trial/StackRegistry.class"
            archive.write(self.root / name, name)
        return jar, hashlib.sha256(jar.read_bytes()).hexdigest()

    def test_retained_native_stack_limits_keep_exact_ids_and_default_operands(self):
        import io
        import json
        import subprocess
        from contextlib import redirect_stderr, redirect_stdout
        from unittest.mock import patch

        import port_batch
        import port_item_maps
        import port_modules

        jar, _ = self.fixture()
        with zipfile.ZipFile(jar, "a") as archive:
            archive.writestr("data/trial/tags/item/woods.json", '{"values":["trial:oak"]}')
            archive.writestr("assets/trial/blockstates/oak.json", "{}")
            archive.writestr("data/" + port_item_maps.FUEL, '{"values":{"#trial:woods":{"burn_time":200}}}')
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()

        def row(path):
            return dict(dialect="forge_plain", owner="trial/StackRegistry", path=path, field=path.upper())

        old_policy = dict(sha256=digest, namespace="trial", profiles=dict(BONE=row("bone"), TOY=row("toy")))
        new_policy = dict(old_policy, native_bindings=["BONE", "TOY"])
        old = profile.released_stack_limits_module(jar, old_policy, digest)
        new = profile.released_stack_limits_module(jar, new_policy, digest)
        self.assertEqual(profile.render_locked_native_stack_limit_binding(old, old_policy, new_policy), new)
        self.assertTrue(new.startswith(old))
        self.assertIn(b'"trial:bone" => BONE_STACK_LIMIT,', new)
        self.assertIn(b'"trial:toy" => TOY_STACK_LIMIT,', new)
        self.assertIn(b"_ => return None,", new)
        self.assertNotIn(b'"trial:default"', new)
        for selection in ([], ["BONE", "BONE"], ["DEFAULT"], [1], "BONE"):
            with self.subTest(selection=selection), self.assertRaises(ValueError):
                profile.render_locked_native_stack_limit_binding(old, old_policy,
                                                                 dict(old_policy, native_bindings=selection))
        for changed in (dict(new_policy, sha256="0" * 64),
                        dict(new_policy, profiles=dict(BONE=row("bone"), TOY=row("default"))),
                        dict(new_policy, namespace="other")):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                profile.render_locked_native_stack_limit_binding(old, old_policy, changed)
        for changed in (old.replace(b" = 16;", b" = 100;"), old + b"\n",
                        old + b"pub(crate) const UNKNOWN_STACK_LIMIT: i32 = 1;\n"):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                profile.render_locked_native_stack_limit_binding(changed, old_policy, new_policy)

        # A Fabric profile has two actual registration IDs for one previously
        # proved operand. The retained binding must use both exact policy paths.
        def binding(path, creative, anonymous):
            return dict(path=path, id_field=path.upper(), holder_field=path, setter="set_" + path,
                        creative=creative, anonymous=anonymous)

        pair = dict(dialect="fabric_boolean_pair", owner="trial/Abstract", entry="trial/Entry",
                    callback="trial/Callback", direct="trial/Direct", holder="trial/Holder",
                    identifier="trial/Identifiers", ids="trial/Ids", item_class="trial/Wireless",
                    parent="trial/Parent", base="trial/Base",
                    bindings=[binding("wireless", False, "trial/Entry$1"),
                              binding("creative_wireless", True, "trial/Entry$2")])
        pair_old = dict(sha256=digest, namespace="trial", profiles={"WIRELESS": pair})
        pair_new = dict(pair_old, native_bindings=["WIRELESS"])
        prior_pair_bytes = profile.render_stack_limit_module({"WIRELESS": 1}, {})
        pair_bytes = profile.render_locked_native_stack_limit_binding(prior_pair_bytes, pair_old, pair_new)
        self.assertTrue(pair_bytes.startswith(prior_pair_bytes))
        for path in (b"wireless", b"creative_wireless"):
            self.assertIn(b'"trial:' + path + b'" => WIRELESS_STACK_LIMIT,', pair_bytes)
        wrong_pair = dict(pair, bindings=[pair["bindings"][0], binding("creative_other", True, "trial/Entry$2")])
        wrong_old = dict(pair_old, profiles={"WIRELESS": wrong_pair})
        with self.assertRaises(ValueError):
            profile.render_locked_native_stack_limit_binding(prior_pair_bytes, wrong_old,
                                                             dict(wrong_old, native_bindings=["WIRELESS"]))

        # Exercise the existing real protected-prior guard and the ordinary
        # release writer against the same bounded archive and raw sibling rule.
        # Isolate inherited Git environment and verify the disposable caller sentinel.
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            port = root / "mods" / "trial"
            (port / "src").mkdir(parents=True)
            (port / "Cargo.toml").write_text('[package]\nname="trial"\n')
            rule = port / profile.ITEM_STACK_LIMITS_RULES
            rule.write_text(json.dumps(old_policy))
            sibling_rule = port / "maps-rules.json"
            sibling_rule.write_text(json.dumps({"namespace": "trial", "tags": ["trial:woods"]}))
            entry = dict(port=str(port), jar=str(jar), sha256=digest)
            output = port / profile.ITEM_STACK_LIMITS_MODULE
            lock = port / port_modules.LOCK
            manifest = root / "stack-manifest.json"
            manifest.write_text(json.dumps([{"port": str(port)}]))

            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args]).decode().strip()

            with patch.object(port_modules, "ROOT", root):
                port_modules.initial_modules(port, jar, ["item_stack_limits", "maps"], expected=digest, write=True)
                port_modules.refresh([entry], ("item_stack_limits", "maps"), write=True, explicit=True)
                self.assertEqual(output.read_bytes(), old)
                prior_lock = json.loads(lock.read_bytes())
                git("init", "-q")
                git("add", "mods")
                git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "prior")
                prior = git("rev-parse", "HEAD")
                git("update-ref", "refs/remotes/origin/main", prior)
                rule.write_text(json.dumps(new_policy))
                git("add", "mods")
                git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "bind")
                selection = [{"port": str(port)}]
                for path, changed in ((sibling_rule, sibling_rule.read_bytes() + b"\n"),
                                      (rule, rule.read_bytes() + b"\n"),
                                      (output, old + b"\n")):
                    original = path.read_bytes()
                    path.write_bytes(changed)
                    try:
                        with self.subTest(path=path), self.assertRaises(ValueError):
                            port_modules.render_locked_native_stack_limits(selection, prior, write=True)
                        self.assertEqual(json.loads(lock.read_bytes()), prior_lock)
                    finally:
                        path.write_bytes(original)
                args = ["--render-locked-native-stack-limits", str(manifest), "--prior-commit", prior, "--json"]

                def invoke(args):
                    with redirect_stdout(io.StringIO()) as stdout, redirect_stderr(io.StringIO()):
                        status = port_batch.main(args)
                    return status, json.loads(stdout.getvalue())

                code, preview = invoke(args)
                self.assertEqual(code, 1)
                self.assertFalse(preview["fresh_archive_verified"])
                self.assertEqual(preview["ports"][0]["changes"], [profile.ITEM_STACK_LIMITS_MODULE, port_modules.LOCK])
                self.assertEqual(output.read_bytes(), old)
                self.assertEqual(invoke([*args, "--write"]), (0, preview))
                self.assertEqual(output.read_bytes(), new)
                complete_lock = json.loads(lock.read_bytes())
                self.assertEqual({k: v for k, v in complete_lock.items() if k != "modules"},
                                 {k: v for k, v in prior_lock.items() if k != "modules"})
                self.assertEqual(complete_lock["modules"]["maps"], prior_lock["modules"]["maps"])
                code, repeat = invoke(args)
                self.assertEqual(code, 0)
                self.assertEqual(repeat["ports"][0]["changes"], [])
                self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])

        PackModTests()._with_isolated_git_fixture(exercise)

    def test_real_named_neo_received_stack_operands(self):
        self.compile_fixture({
            "net/minecraft/world/item/Item": """public class Item {
                public static class Properties {
                    public Properties stacksTo(int size) { return this; }
                    public Properties setId(net.minecraft.resources.ResourceKey id) { return this; }
                }
                public Item(Properties props) {}
            }""",
            "net/minecraft/resources/Identifier": "public class Identifier {}",
            "net/minecraft/resources/ResourceKey": """public class ResourceKey {
                public static ResourceKey create(ResourceKey key, Identifier id) { return new ResourceKey(); }
            }""",
            "net/minecraft/core/registries/Registries": """import net.minecraft.resources.ResourceKey;
                public class Registries { public static final ResourceKey ITEM = null; }
            """,
            "net/neoforged/neoforge/registries/DeferredItem": "public class DeferredItem<T> {}",
            "net/neoforged/neoforge/registries/DeferredRegister": """
                import java.util.function.Function;
                import net.minecraft.resources.Identifier;
                import net.minecraft.world.item.Item;
                public class DeferredRegister<T> {
                    public static Items createItems(String namespace) { return new Items(); }
                    public static class Items extends DeferredRegister<Item> {
                        public <I extends Item> DeferredItem<I> register(String path, Function<Identifier,I> factory) {
                            return new DeferredItem<>();
                        }
                    }
                }
            """,
            "library/ItemFlib": """import net.minecraft.world.item.Item;
                public class ItemFlib extends Item { public ItemFlib(Properties properties) { super(properties); } }
            """,
            "trial/Registry": """
                import net.minecraft.world.item.Item;
                import net.minecraft.resources.Identifier;
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.core.registries.Registries;
                import net.neoforged.neoforge.registries.*;
                import library.ItemFlib;
                public class Registry {
                    public static final DeferredRegister.Items ITEMS = DeferredRegister.createItems("trial");
                    public static final DeferredRegister.Items OTHER = DeferredRegister.createItems("other");
                    public static class NamedItems {
                        public static final DeferredItem<Remote> FIRST =
                            ITEMS.register("first", id -> new Remote(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, id))));
                        public static final DeferredItem<Item> SECOND =
                            ITEMS.register("second", id -> new Remote(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, id))));
                        public static final DeferredItem<Remote> FOREIGN =
                            OTHER.register("foreign", id -> new Remote(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, id))));
                        public static final DeferredItem<Remote> WRONG_ID =
                            ITEMS.register("wrong_id", id -> new Remote(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, new Identifier()))));
                        public static final DeferredItem<Discarding> DISCARDED =
                            ITEMS.register("discarded", id -> new Discarding(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, id))));
                        public static final DeferredItem<Repeated> REPEATED =
                            ITEMS.register("repeated", id -> new Repeated(new Item.Properties().setId(ResourceKey.create(Registries.ITEM, id))));
                    }
                }
                class Remote extends ItemFlib { Remote(Item.Properties properties) { super(properties.stacksTo(1)); } }
                class Discarding extends ItemFlib { Discarding(Item.Properties properties) { super(new Item.Properties().stacksTo(1)); } }
                class Repeated extends ItemFlib { Repeated(Item.Properties properties) { super(properties.stacksTo(1).stacksTo(1)); } }
            """,
        })
        jar = self.root / "neo-literal-stack.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("META-INF/neoforge.mods.toml", '[[mods]]\nmodId="trial"\n')
            for path in sorted((self.root / "trial").glob("*.class")):
                archive.write(path, path.relative_to(self.root).as_posix())
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()

        def row(path, item="Remote", factory_return=None):
            return dict(dialect="neo_received_operand", owner="trial/Registry$NamedItems",
                        registry_owner="trial/Registry", registry_field="ITEMS", path=path, field=path.upper(),
                        item_class="trial/" + item, parent="library/ItemFlib",
                        factory_return=factory_return or "trial/" + item)

        def policy(profiles, source=digest, namespace="trial"):
            return dict(sha256=source, namespace=namespace, profiles=profiles)

        selected = dict(FIRST=row("first"), SECOND=row("second", factory_return=profile.ITEM))
        actual = profile.released_stack_limits_module(jar, policy(selected), digest)
        for name in (b"FIRST", b"SECOND"):
            self.assertIn(b"pub(crate) const " + name + b"_STACK_LIMIT: i32 = 1;", actual)
        reviewed = dict(policy(selected), native_bindings=["FIRST", "SECOND"])
        bound = profile.released_stack_limits_module(jar, reviewed, digest)
        self.assertEqual(profile.render_locked_native_stack_limit_binding(actual, policy(selected), reviewed), bound)
        self.assertTrue(bound.startswith(actual))
        self.assertIn(b'"trial:first" => FIRST_STACK_LIMIT,', bound)
        self.assertIn(b'"trial:second" => SECOND_STACK_LIMIT,', bound)
        for bad in (row("foreign"), row("wrong_id"), row("discarded", "Discarding"), row("repeated", "Repeated"),
                    dict(row("first"), field="SECOND"), dict(row("first"), registry_field="OTHER"),
                    dict(row("first"), parent="library/Other"), dict(row("first"), factory_return=profile.ITEM)):
            with self.subTest(rejected=bad), self.assertRaises(ValueError):
                profile.released_stack_limits_module(jar, policy({bad["path"].upper(): bad}), digest)
        with self.assertRaisesRegex(ValueError, "registry root"):
            profile.released_stack_limits_module(jar, policy(selected, namespace="other"), digest)
        shadow = self.root / "shadow-neo-stack.jar"
        with zipfile.ZipFile(jar) as source, zipfile.ZipFile(shadow, "w") as output:
            for info in source.infolist():
                output.writestr(info, source.read(info))
            name = "library/ItemFlib.class"
            output.write(self.root / name, name)
        changed = hashlib.sha256(shadow.read_bytes()).hexdigest()
        with self.assertRaisesRegex(ValueError, "shadows the reviewed item stack API"):
            profile.released_stack_limits_module(shadow, policy(selected, changed), changed)

    def test_real_named_forge_literal_stack_properties(self):
        jar, digest = self.fixture()
        def row(path):
            return dict(dialect="forge_plain", owner="trial/StackRegistry", path=path, field=path.upper())
        def generate(profiles, source=digest, expected=digest):
            return profile.released_stack_limits_module(
                jar, dict(sha256=source, namespace="trial", profiles=profiles), expected)
        actual = generate(dict(BONE=row("bone"), TOY=row("toy")))
        self.assertIn(b"pub(crate) const BONE_STACK_LIMIT: i32 = 16;", actual)
        self.assertIn(b"pub(crate) const TOY_STACK_LIMIT: i32 = 1;", actual)
        for path in ("default", "repeated", "computed"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                generate({path.upper(): row(path)})
        with self.assertRaises(ValueError):
            generate(dict(BONE=dict(row("bone"), field="TOY")))
        with self.assertRaises(ValueError):
            generate(dict(BONE=row("bone")), expected="0" * 64)

        # The exact primary and local rule are the entire new family's input
        # closure. Exercise the ordinary parent-only initial writer on two
        # independent real compiled source paths, with no lock publication.
        import json
        from unittest.mock import patch
        import port_modules

        entries, ports = [], []
        for name in ("stack_one", "stack_two"):
            port = self.root / "mods" / name
            (port / "src").mkdir(parents=True)
            (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n')
            policy = dict(sha256=digest, namespace="trial", profiles=dict(BONE=row("bone")))
            (port / profile.ITEM_STACK_LIMITS_RULES).write_text(json.dumps(policy))
            clone = self.root / f"{name}.jar"
            clone.write_bytes(jar.read_bytes())
            entries.append(dict(port=str(port), jar=str(clone), sha256=digest))
            ports.append(port)
        with patch.object(port_modules, "ROOT", self.root):
            serial = port_modules.initial_batch(entries, ["item_stack_limits"], jobs=1)
            parallel = port_modules.initial_batch(entries, ["item_stack_limits"], jobs=2)
            self.assertEqual(serial, parallel)
            for port in ports:
                self.assertFalse((port / profile.ITEM_STACK_LIMITS_MODULE).exists())
                self.assertFalse((port / port_modules.LOCK).exists())
            self.assertEqual(port_modules.initial_batch(entries, ["item_stack_limits"], write=True), serial)
        expected_output = generate(dict(BONE=row("bone")))
        for port, report in zip(ports, serial, strict=True):
            self.assertEqual((port / profile.ITEM_STACK_LIMITS_MODULE).read_bytes(), expected_output)
            self.assertEqual(report["generated_sha256"], {
                profile.ITEM_STACK_LIMITS_MODULE: hashlib.sha256(expected_output).hexdigest()})
            self.assertFalse(report["receipt_written"])
            self.assertFalse((port / port_modules.LOCK).exists())

        with zipfile.ZipFile(jar, "a") as archive:
            name = "net/minecraft/world/item/Item.class"
            archive.write(self.root / name, name)
        shadow = hashlib.sha256(jar.read_bytes()).hexdigest()
        with self.assertRaisesRegex(ValueError, "shadows"):
            generate(dict(BONE=row("bone")), source=shadow, expected=shadow)



    def test_real_named_registrate_stack_transformer(self):
        self.compile_fixture({
            "net/minecraft/world/item/Item": """public class Item {
                public static class Properties {
                    public Properties stacksTo(int size) { return this; }
                }
                public Item(Properties props) {}
            }""",
            "net/minecraft/client/resources/model/BakedModel": "public interface BakedModel {}",
            "com/tterrag/registrate/util/nullness/NonNullFunction": """
                public interface NonNullFunction<T, R> { R apply(T value); }
            """,
            "com/tterrag/registrate/util/nullness/NonNullUnaryOperator": """
                public interface NonNullUnaryOperator<T> { T apply(T value); }
            """,
            "com/tterrag/registrate/util/nullness/NonNullConsumer": """
                public interface NonNullConsumer<T> { void accept(T value); }
            """,
            "com/tterrag/registrate/util/entry/ItemEntry": "public class ItemEntry<T> {}",
            "com/tterrag/registrate/builders/Builder": """
                import com.tterrag.registrate.util.nullness.NonNullConsumer;
                public class Builder<T, B extends Builder<T, B>> {
                    @SuppressWarnings("unchecked")
                    public B onRegister(NonNullConsumer<? super T> consumer) { return (B)this; }
                }
            """,
            "com/tterrag/registrate/builders/ItemBuilder": """
                import com.tterrag.registrate.util.nullness.*;
                import com.tterrag.registrate.util.entry.ItemEntry;
                import net.minecraft.world.item.Item;
                public class ItemBuilder<T extends Item> extends Builder<T, ItemBuilder<T>> {
                    public ItemBuilder<T> properties(NonNullUnaryOperator<Item.Properties> props) { return this; }
                    public ItemBuilder<T> lang(String text) { return this; }
                    public ItemEntry<T> register() { return new ItemEntry<>(); }
                }
            """,
            "com/simibubi/create/foundation/data/CreateRegistrate": """
                import java.util.function.Supplier;
                import net.minecraft.world.item.Item;
                import net.minecraft.client.resources.model.BakedModel;
                import com.tterrag.registrate.util.nullness.*;
                import com.tterrag.registrate.builders.ItemBuilder;
                public class CreateRegistrate {
                    public static CreateRegistrate create(String id) { return new CreateRegistrate(); }
                    public <T extends Item> ItemBuilder<T> item(String id,
                            NonNullFunction<Item.Properties,T> ctor) { return new ItemBuilder<>(); }
                    public static <T extends Item> NonNullConsumer<? super T> itemModel(
                            Supplier<NonNullFunction<BakedModel,? extends BakedModel>> supplier) { return item -> {}; }
                }
            """,
            "com/simibubi/create/Create": """
                import com.simibubi.create.foundation.data.CreateRegistrate;
                public class Create {
                    private static final CreateRegistrate REGISTRATE = CreateRegistrate.create("create");
                    public static CreateRegistrate registrate() { return REGISTRATE; }
                }
            """,
            "trial/Goggles": """
                import net.minecraft.world.item.Item;
                public class Goggles extends Item { public Goggles(Properties props) { super(props); } }
            """,
            "trial/GoggleModel": """
                import net.minecraft.client.resources.model.BakedModel;
                public class GoggleModel implements BakedModel { public GoggleModel(BakedModel model) {} }
            """,
            "com/simibubi/create/AllItems": """
                import com.simibubi.create.foundation.data.CreateRegistrate;
                import com.tterrag.registrate.util.entry.ItemEntry;
                import trial.Goggles;
                import trial.GoggleModel;
                public class AllItems {
                    private static final CreateRegistrate REGISTRATE = Create.registrate();
                    public static final ItemEntry<Goggles> GOGGLES = REGISTRATE.item("goggles", Goggles::new)
                        .properties(p -> p.stacksTo(1))
                        .onRegister(CreateRegistrate.itemModel(() -> GoggleModel::new))
                        .lang("Engineer's Goggles").register();
                    public static final ItemEntry<Goggles> DOUBLE = REGISTRATE.item("double", Goggles::new)
                        .properties(p -> p.stacksTo(1)).properties(p -> p.stacksTo(16))
                        .onRegister(CreateRegistrate.itemModel(() -> GoggleModel::new))
                        .lang("Duplicate").register();
                }
            """,
        })
        jar = self.root / "registrate-stack.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for owner in ("com/simibubi/create/Create", "com/simibubi/create/AllItems",
                          "trial/Goggles", "trial/GoggleModel"):
                name = owner + ".class"
                archive.write(self.root / name, name)
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        row = dict(dialect="registrate", owner="com/simibubi/create/AllItems",
                   path="goggles", field="GOGGLES", item_class="trial/Goggles", model_class="trial/GoggleModel")
        policy = dict(sha256=digest, namespace="create", profiles=dict(GOGGLES=row))
        self.assertIn(b"pub(crate) const GOGGLES_STACK_LIMIT: i32 = 1;",
                      profile.released_stack_limits_module(jar, policy, digest))
        for changed in (dict(policy, profiles=dict(DOUBLE=dict(row, path="double", field="DOUBLE"))),
                        dict(policy, profiles=dict(GOGGLES=dict(row, model_class="trial/Goggles"))),
                        dict(policy, namespace="wrong")):
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                profile.released_stack_limits_module(jar, changed, digest)



    def test_direct_shared_item_constructor_only_accepts_the_exact_id_branch_and_parent_chain(self):
        rule = dict(item_class="trial/Wireless", parent="trial/NetworkItem", base="trial/EnergyItem")
        item, parent, base = (rule[k] for k in ("item_class", "parent", "base"))
        props = profile.PROPS
        identity = "net/minecraft/resources/Identifier"
        key = "net/minecraft/resources/ResourceKey"
        api = "com/refinedmods/refinedstorage/common/api/RefinedStorageApi"
        energy = "com/refinedmods/refinedstorage/common/api/support/energy/EnergyItemHelper"
        network = "com/refinedmods/refinedstorage/common/api/support/network/item/NetworkItemHelper"
        ids = {False: ("GETSTATIC", "trial/Ids", "NORMAL", f"L{identity};"),
               True: ("GETSTATIC", "trial/Ids", "CREATIVE", f"L{identity};")}
        reference = ("GETSTATIC", api, "INSTANCE", f"L{api};")
        pd = f"(L{props};L{energy};L{network};)V"
        bd = f"(L{props};L{energy};)V"
        body = [
            ("INSTANCE",), profile.load(0), *constructor(props),
            ("INT", "1"), ("INVOKEVIRTUAL", props, "stacksTo", f"(I)L{props};"),
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "ITEM", f"L{key};"),
            profile.load(1), ("IFEQ", "11"), ids[True], ("GOTO", "12"), ids[False],
            ("INVOKESTATIC", key, "create", f"(L{key};L{identity};)L{key};"),
            ("INVOKEVIRTUAL", props, "setId", f"(L{key};)L{props};"),
            reference, ("INVOKEINTERFACE", api, "getEnergyItemHelper", f"()L{energy};"),
            reference, ("INVOKEINTERFACE", api, "getNetworkItemHelper", f"()L{network};"),
            ("INVOKESPECIAL", parent, "<init>", pd), profile.load(0), profile.load(1),
            ("PUTFIELD", item, "creative", "Z"), ("RETURN",),
        ]
        parent_body = [("INSTANCE",), profile.load(0), profile.load(1), profile.load(2),
                       ("INVOKESPECIAL", base, "<init>", bd), profile.load(0), profile.load(3),
                       ("PUTFIELD", parent, "helper", f"L{network};"), ("RETURN",)]
        base_body = [("INSTANCE",), profile.load(0), profile.load(1),
                     ("INVOKESPECIAL", profile.ITEM, "<init>", f"(L{props};)V"),
                     profile.load(0), profile.load(2), ("PUTFIELD", base, "helper", f"L{energy};"), ("RETURN",)]
        frames = {(item, "<type>", parent): [], (parent, "<type>", base): [], (base, "<type>", profile.ITEM): [],
                  (item, "<init>", "(Z)V"): body, (parent, "<init>", pd): parent_body, (base, "<init>", bd): base_body}
        self.assertEqual(profile._fabric_stack_constructor(frames, rule, ids), 1)
        for entry, index, value in (
                ((item, "<init>", "(Z)V"), 9, ("IFEQ", "4")),
                ((item, "<init>", "(Z)V"), 10, ids[False]),
                ((item, "<init>", "(Z)V"), 11, ("GOTO", "10")),
                ((item, "<init>", "(Z)V"), 8, profile.load(0)),
                ((parent, "<init>", pd), 2, profile.load(2)),
                ((base, "<init>", bd), 2, profile.load(0))):
            changed = dict(frames)
            changed[entry] = list(changed[entry])
            changed[entry][index] = value
            with self.subTest(entry=entry, index=index), self.assertRaises(ValueError):
                profile._fabric_stack_constructor(changed, rule, ids)

    def test_fabric_named_item_supplier_binds_same_receiver_id_and_bool(self):
        rule = dict(owner="trial/AbstractInit", entry="trial/Init", callback="trial/Callback",
                    direct="trial/Direct", holder="trial/Items", item_class="trial/Wireless")
        entry, item, holder, callback = (rule[k] for k in ("entry", "item_class", "holder", "callback"))
        anon = "trial/Init$5"
        ident = ("GETSTATIC", "trial/Ids", "NORMAL", "Lnet/minecraft/resources/Identifier;")
        supplier = "Ljava/util/function/Supplier;"
        call_desc = "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Supplier;)Ljava/util/function/Supplier;"
        handle = ("LAMBDA", "get", f"(L{entry};){supplier}", "VIRTUAL", entry, "lambda$items$1", f"()L{item};")
        code = [("GETSTATIC", holder, "INSTANCE", f"L{holder};"), profile.load(1), ident, profile.load(0),
                handle, ("INVOKEINTERFACE", callback, "register", call_desc),
                ("INVOKEVIRTUAL", holder, "setNormal", f"({supplier})V")]
        desc = f"(L{entry};Z)V"
        body = [("INSTANCE",), ("NEW", anon), ("DUP",), profile.load(0), ("INT", "0"),
                ("INVOKESPECIAL", anon, "<init>", desc), ("ARETURN",)]
        ctor = [("INSTANCE",), profile.load(1), ("DUP",),
                ("INVOKESTATIC", "java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                ("POP",), ("POP",), profile.load(0), profile.load(2),
                ("INVOKESPECIAL", item, "<init>", "(Z)V"), ("RETURN",)]
        frames = {handle[4:]: body, (anon, "<type>", item): [], (anon, "<init>", desc): ctor}
        binding = dict(anonymous=anon, creative=False)
        profile._fabric_stack_registered_factory(frames, rule, binding, ident, code, 6, call_desc)
        for changed_code in (code[:2] + [("GETSTATIC", "trial/Ids", "OTHER", ident[-1])] + code[3:],
                             code[:3] + [profile.load(1)] + code[4:]):
            with self.assertRaises(ValueError):
                profile._fabric_stack_registered_factory(frames, rule, binding, ident, changed_code, 6, call_desc)
        with self.assertRaises(ValueError):
            profile._fabric_stack_registered_factory(frames, rule, dict(binding, creative=True), ident, code, 6, call_desc)
        for local in ("0", "1"):
            prefix = [profile.load(2), ("STORE", local)]
            with self.subTest(reassigned=local), self.assertRaises(ValueError):
                profile._fabric_stack_registered_factory(frames, rule, binding, ident,
                                                         prefix + code, 8, call_desc)
        wrong = dict(frames)
        for index, value in ((2, profile.load(0)), (3, ("INVOKESTATIC", "trial/Foreign", "check", "()V")),
                             (5, ("DUP",)), (7, profile.load(1))):
            wrong[anon, "<init>", desc] = [*ctor[:index], value, *ctor[index+1:]]
            with self.subTest(index=index), self.assertRaises(ValueError):
                profile._fabric_stack_registered_factory(wrong, rule, binding, ident, code, 6, call_desc)

    def test_fabric_main_item_callback_uses_one_direct_item_registry_local(self):
        rule = dict(owner="trial/AbstractInit", entry="trial/Init", callback="trial/Callback",
                    direct="trial/Direct")
        desc = "(Ltrial/Callback;)V"
        entry, direct = rule["entry"], rule["direct"]
        body = [
            ("NEW", direct), ("DUP",),
            ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "ITEM",
             "Lnet/minecraft/core/DefaultedRegistry;"),
            ("INVOKESPECIAL", direct, "<init>", "(Lnet/minecraft/core/Registry;)V"),
            ("STORE", "1"), profile.load(0), profile.load(1),
            ("INVOKEVIRTUAL", entry, "registerItems", desc),
            profile.load(0), profile.load(1), ("INVOKEVIRTUAL", entry, "registerCustomItems", desc),
            ("RETURN",),
        ]
        profile._fabric_stack_callback_site(body, rule, desc)
        with self.assertRaises(ValueError):
            profile._fabric_stack_callback_site([profile.load(2), ("STORE", "0"), *body], rule, desc)
        self.assertFalse(profile._reassigned_reference([profile.load(0), ("STORE", "2")], {"0", "1"}))
        self.assertTrue(profile._reassigned_reference([("INC", "1", "1")], {"0", "1"}))
        for index, value in ((2, ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "BLOCK",
                                  "Lnet/minecraft/core/DefaultedRegistry;")),
                             (4, ("STORE", "2")), (9, profile.load(2)),
                             (7, ("INVOKEVIRTUAL", entry, "unknown", desc))):
            changed = [*body[:index], value, *body[index+1:]]
            with self.subTest(index=index), self.assertRaises(ValueError):
                profile._fabric_stack_callback_site(changed, rule, desc)
