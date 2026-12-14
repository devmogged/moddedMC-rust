"""Recognize literal ItemLike arrays in Java TemptGoal registrations."""

import re
from collections import Counter

from port_items import FORGE, ITEM, NEO, registries
from port_spawns import resource

ITEM_LIKE = "net/minecraft/world/level/ItemLike"
INGREDIENT = "net/minecraft/world/item/crafting/Ingredient"
INGREDIENT_TYPE = f"L{INGREDIENT};"
SUPPLIER = "Ljava/util/function/Supplier;"
ARGS = "Ljava/lang/String;" + SUPPLIER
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
    if len(code) != 14 or call[3] != f"({ARGS}I)L{holder};":
        return None
    if code[0][0] != "GETSTATIC" or code[5][0] != "GETSTATIC":
        return None
    namespace = blocks.get(code[0][1:])
    if not namespace or namespace != items.get(code[5][1:]) or code[0][-1] != code[5][-1]:
        return None
    if (code[9][0] == "INVOKESTATIC" and code[9][-1] == f"(IL{holder};){SUPPLIER}" and code == [
            code[0], ("ALOAD_0",), ("ALOAD_1",), register, ("ASTORE_3",),
            code[5], ("ALOAD_0",), ("ILOAD_2",), ("ALOAD_3",), code[9],
            register, ("POP",), ("ALOAD_3",), ("ARETURN",)]):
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
                    literal, factory = code[start:start+2]
                else:
                    continue
                if namespace and literal[0] == "STRING" and factory[0] == "SUPPLIER":
                    key = f"{namespace}:{literal[1]}"
                    if resource(key):
                        result[store[1:]] = key
    return result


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


def scenario(package, policy, chosen):
    """Check that the registered logical mob actually approaches each lure."""
    if not re.fullmatch("[a-z][a-z0-9_-]{0,62}", package):
        raise ValueError("invalid package name")
    lines = [f"mods target/mods/{package}.mmc", "start", "cmd difficulty normal",
             "cmd gamerule minecraft:spawn_mobs false", "cmd time set midnight",
             "botstart keeper", r"await 30 \[bot\] joined as keeper", "cmd gamemode creative keeper",
             "cmd tp keeper 8.5 152 4.5 0 0", r"await 30 \[bot\] teleported to .*8\.5.*152\.0.*4\.5",
             "await-cmd 30 ^Test passed$ && execute if loaded 8 152 11",
             "cmd fill 0 151 0 15 151 15 minecraft:stone", "cmd fill 0 152 0 15 166 15 minecraft:air",
             "cmd gamemode survival keeper"]
    # Make the player cross the arena twice. Measure center distance with
    # room for the collision box of a five-block-wide mob.
    count = 0
    for kind, rows in sorted(chosen.items()):
        for row in rows:
            for item in row["sdk"].get("tempt", []):
                if not (carrier := policy[kind].get("carrier")):
                    raise ValueError(f"{kind}: supply a reviewed carrier for movement checks")
                tag = f"tempt{count}"
                hand, slot = ("offhand", -106) if count % 2 else ("mainhand", 0)
                lines.extend([f"# {kind} approaches {item} in the {hand}.", "cmd clear keeper",
                              "cmd tp keeper 8.5 152 3.5 0 0",
                              f"cmd item replace entity keeper weapon.{hand} with {item}",
                              f'await-cmd 5 following entity data: "{re.escape(item)}"$ && '
                              f'data get entity keeper Inventory[{{Slot:{slot}b}}].id',
                              f'cmd summon {carrier} 8.5 152 11.5 '
                              f'{{PersistenceRequired:1b,Tags:["{tag}"],data:{{moddedmc:{{mob:"{kind}"}}}}}}'])
                verify = f'await-cmd 10 ^Test passed && execute if entity @e[tag={tag},x=8.5,y=152,'
                close = f'distance=..4.5,nbt={{data:{{moddedmc:{{mob:"{kind}"}}}}}}]'
                lines.append(f"{verify}z=3.5,{close}")
                if not row["sdk"]["can_scare"]:
                    lines.extend(["cmd tp keeper 8.5 152 13.5 180 0", f"{verify}z=13.5,{close}"])
                lines.append(f"cmd kill @e[tag={tag}]")
                count += 1
    if not count:
        raise ValueError("no selected TemptGoal to test")
    lines.extend([r"reject (?i)panicked|trapped|failed to register|\[bot\] error", "bot quit", "stop"])
    return ("\n".join(lines) + "\n").encode()
