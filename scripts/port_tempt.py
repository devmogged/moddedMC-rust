"""Recognize literal items and symbolic item tag alternatives in TemptGoal registrations."""

from collections import Counter

from port_items import FORGE, ITEM, NEO, registries
from port_spawns import resource

ITEM_LIKE = "net/minecraft/world/level/ItemLike"
INGREDIENT = "net/minecraft/world/item/crafting/Ingredient"
INGREDIENT_TYPE = f"L{INGREDIENT};"
TAG = "Lnet/minecraft/tags/TagKey;"
TAG_VALUE = INGREDIENT + "$TagValue"
# Registry keys, not merely erased TagKey objects. Preserve the verified
# 1.20.1 SRG aliases used by the legacy food and entity gates.
TAG_RESOURCE_KEY = "Lnet/minecraft/resources/ResourceKey;"
TAG_LOCATION = "net/minecraft/resources/ResourceLocation"
TAG_PAIR = "(Ljava/lang/String;Ljava/lang/String;)"
TAG_REGISTRIES = {
    "ITEM": "item", "f_256913_": "item",
    "BLOCK": "block", "f_256747_": "block",
    "ENTITY_TYPE": "entity_type", "f_256939_": "entity_type",
    "FLUID": "fluid", "f_256808_": "fluid",
}


def tag_registry(op):
    if (len(op) == 4 and op[:2] == ("GETSTATIC", "net/minecraft/core/registries/Registries")
            and op[3] == TAG_RESOURCE_KEY):
        return TAG_REGISTRIES.get(op[2])
    return None


def tag_create(op):
    return op in {("INVOKESTATIC", TAG[1:-1], name, f"({TAG_RESOURCE_KEY}L{TAG_LOCATION};){TAG}")
                  for name in ("create", "m_203882_")}


def literal_tag_path(code, path):
    """Read one exact TagKey.create registry + literal namespace + supplied path."""
    if len(code) not in (5, 7) or not (registry := tag_registry(code[0])) or not tag_create(code[-1]):
        return None
    location = code[1:-1]
    if location[:2] == [("NEW", TAG_LOCATION), ("DUP",)]:
        if location[-1] != ("INVOKESPECIAL", TAG_LOCATION, "<init>", TAG_PAIR + "V"):
            return None
        location = location[2:]
    elif location[-1] != ("INVOKESTATIC", TAG_LOCATION, "fromNamespaceAndPath", TAG_PAIR + f"L{TAG_LOCATION};"):
        return None
    if (len(location) == 3 and len(location[0]) == 2 and location[0][0] == "STRING"
            and location[1] == path and resource(location[0][1] + ":x")):
        return registry, location[0][1]
    return None


def literal_tag_helper(body):
    """Both compact and typed readers of the same unmodified String helper."""
    if body[:1] == [("STATIC",)]:
        body, path = body[1:], ("LOAD", "0")
    else:
        path = ("ALOAD_0",)
    if body[-1:] != [("ARETURN",)]:
        return None
    return literal_tag_path(body[:-1], path)

SUPPLIER = "Ljava/util/function/Supplier;"
ARGS = "Ljava/lang/String;" + SUPPLIER
FOOD = "Lnet/minecraft/world/food/FoodProperties;"
REGISTRIES = {
    FORGE: "net/minecraftforge/registries/RegistryObject",
    NEO: "net/neoforged/neoforge/registries/DeferredHolder",
}
# Mojang Items fields and Forge 1.20.1 joined.tsrg. Never derive a path from
# an unknown field name. The ID can differ from the Java constant.
SRG = {
    "f_41867_": "seagrass", "f_41939_": "dandelion", "f_41910_": "kelp",
    "f_41911_": "bamboo", "f_42129_": "hay_block", "f_42410_": "apple",
    "f_42404_": "wheat_seeds", "f_42405_": "wheat", "f_42485_": "porkchop",
    "f_42436_": "golden_apple", "f_42518_": "slime_ball", "f_42526_": "cod",
    "f_42527_": "salmon", "f_42528_": "tropical_fish", "f_42530_": "cooked_cod",
    "f_42531_": "cooked_salmon", "f_42500_": "bone", "f_42501_": "sugar",
    "f_42577_": "pumpkin_seeds", "f_42578_": "melon_seeds", "f_42579_": "beef",
    "f_42581_": "chicken", "f_42589_": "potion", "f_42591_": "spider_eye",
    "f_42619_": "carrot", "f_42620_": "potato", "f_42677_": "golden_carrot",
    "f_42697_": "rabbit", "f_42658_": "mutton", "f_42732_": "beetroot",
    "f_42733_": "beetroot_seeds", "f_42780_": "sweet_berries",
    "f_151079_": "glow_berries", "f_42787_": "honey_bottle",
}
VANILLA = {**SRG, **{key.upper(): key for key in SRG.values()}}


def paired_registry(methods, call, items, blocks, register, holder):
    """A helper registers a block and its item with the same key, returning the block."""
    code = methods.get(call[1:], [])
    if call[3] == f"({ARGS})L{holder};":
        if (len(code) != 5 or code[:2] != [("ALOAD_0",), ("ALOAD_1",)] or code[2][0] != "INT"
                or code[3][0] != "INVOKESTATIC" or code[4] != ("ARETURN",)):
            return None
        call = code[3]
        code = methods.get(call[1:], [])
    if len(code) != 14 or call[3] not in {f"({ARGS}I)L{holder};", f"({ARGS}{FOOD})L{holder};"}:
        return None
    if code[0][0] != "GETSTATIC" or code[5][0] != "GETSTATIC":
        return None
    namespace = blocks.get(code[0][1:])
    if not namespace or namespace != items.get(code[5][1:]) or code[0][-1] != code[5][-1]:
        return None
    if call[3] == f"({ARGS}{FOOD})L{holder};":
        if code[9][0] != "EDIBLE_CAPTURE" or not code[9][-1].startswith(f"(L{holder};{FOOD})L"):
            return None
        capture = [("ALOAD_3",), ("ALOAD_2",)]
    else:
        if code[9][0] != "INVOKESTATIC" or code[9][-1] != f"(IL{holder};){SUPPLIER}":
            return None
        capture = [("ILOAD_2",), ("ALOAD_3",)]
    if code == [
            code[0], ("ALOAD_0",), ("ALOAD_1",), register, ("ASTORE_3",),
            code[5], ("ALOAD_0",), *capture, code[9],
            register, ("POP",), ("ALOAD_3",), ("ARETURN",)]:
        return namespace
    return None


def aliases(methods):
    """Index unambiguous final fields by their loader registrations, not their spelling."""
    initializers = {owner: code for (owner, name, _), code in methods.items() if name == "<clinit>"}
    writes = Counter(op[1:] for code in initializers.values() for op in code if op[0] == "PUTSTATIC")

    def named(kind):
        return {field: ns for field, ns in registries(methods, kind).items()
                if writes[field] == 1 and (field[0], "<register>", field[1]) in methods}

    items, blocks = named("ITEM"), named("BLOCK")
    result = {}
    for owner, code in initializers.items():
        for i, store in enumerate(code):
            if (i < 3 or store[:2] != ("PUTSTATIC", owner) or writes[store[1:]] != 1
                    or (owner, "<holder>", store[2]) not in methods):
                continue
            for registry, holder in REGISTRIES.items():
                if store[-1] != f"L{holder};":
                    continue
                register = ("INVOKEVIRTUAL", registry, "register", f"({ARGS})L{holder};")
                call = code[i-1]
                if call == register and i >= 4 and code[i-4][0] == "GETSTATIC":
                    namespace = items.get(code[i-4][1:])
                    literal, factory = code[i-3:i-1]
                elif call[0] == "INVOKESTATIC":
                    namespace = paired_registry(methods, call, items, blocks, register, holder)
                    start = i - 3
                    if call[-1] == f"({ARGS}I)L{holder};":
                        if i < 4 or code[i-2][0] != "INT":
                            continue
                        start -= 1
                    elif call[-1] == f"({ARGS}{FOOD})L{holder};":
                        if i < 4 or code[i-2][0] != "GETSTATIC" or code[i-2][-1] != FOOD:
                            continue
                        start -= 1
                    literal, factory = code[start:start+2]
                else:
                    continue
                if namespace and literal[0] == "STRING" and factory[0] == "SUPPLIER":
                    key = f"{namespace}:{literal[1]}"
                    if resource(key):
                        result[store[1:]] = key
    return result


def tag_fields(code):
    """One Ingredient, including ordered alternatives. Never flatten a tag to its current items."""
    if len(code) == 1 and code[0][0] == "GETSTATIC" and code[0][3] == INGREDIENT_TYPE:
        return [code[0][1:]]
    if (len(code) == 2 and code[0][0] == "GETSTATIC" and code[0][3] == TAG
            and code[1] in {("INVOKESTATIC", INGREDIENT, name, f"({TAG}){INGREDIENT_TYPE}")
                            for name in ("of", "m_204132_")}):
        return [code[0][1:]]
    if (len(code) < 11 or code[0][0] != "INT" or code[1] != ("ANEWARRAY", TAG_VALUE)
            or code[-2] != ("INVOKESTATIC", "java/util/stream/Stream", "of",
                            "([Ljava/lang/Object;)Ljava/util/stream/Stream;")
            or code[-1] not in {("INVOKESTATIC", INGREDIENT, name, f"(Ljava/util/stream/Stream;){INGREDIENT_TYPE}")
                                for name in ("fromValues", "m_43938_")}):
        return None
    count = int(code[0][1])
    if not 1 <= count <= 64 or len(code) != 4 + count * 7:
        return None
    fields = []
    for index in range(count):
        i = 2 + index * 7
        field = code[i+4]
        if (field[0] != "GETSTATIC" or field[3] != TAG or code[i:i+7] != [
                ("DUP",), ("INT", str(index)), ("NEW", TAG_VALUE), ("DUP",), field,
                ("INVOKESPECIAL", TAG_VALUE, "<init>", f"({TAG})V"), ("AASTORE",)]):
            return None
        fields.append(field[1:])
    return fields


def ingredient(code, fields):
    if (len(code) < 7 or code[0][0] != "INT" or code[1] != ("ANEWARRAY", ITEM_LIKE)
            or code[-1] not in {("INVOKESTATIC", INGREDIENT, name, f"([L{ITEM_LIKE};){INGREDIENT_TYPE}")
                                for name in ("of", "m_43929_")}):
        return None
    count = int(code[0][1])
    if not 1 <= count <= 64:
        return None
    items = []
    i = 2
    for index in range(count):
        if (i + 3 >= len(code) or code[i:i+2] != [("DUP",), ("INT", str(index))]
                or code[i+2][0] != "GETSTATIC"):
            return None
        field = code[i+2][1:]
        i += 3
        if field[0] == ITEM + "s" and field[-1] == f"L{ITEM};" and field[1] in VANILLA:
            items.append("minecraft:" + VANILLA[field[1]])
        elif field in fields:
            holder = field[-1][1:-1]
            if code[i:i+2] != [("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"), ("CHECKCAST", ITEM_LIKE)]:
                return None
            items.append(fields[field])
            i += 2
        else:
            return None
        if i >= len(code) or code[i] != ("AASTORE",):
            return None
        i += 1
    return items if i == len(code) - 1 else None
