"""Read Forge block/item pairs and legacy material builder names."""

from port_classfile import constructor, initializers
from port_items import FORGE, PROPS
from port_wrappers import PARAMS, STRING, SUPPLIER

HOLDER = "Lnet/minecraftforge/registries/RegistryObject;"
DISPATCH = f"(I{HOLDER}){SUPPLIER}"
REGISTER = ("INVOKEVIRTUAL", FORGE, "register", PARAMS + HOLDER)
CITADEL = "com/github/alexthe666/citadel/item/BlockItemWithSupplier"
BLOCK = "net/minecraft/world/level/block/Block"
BLOCK_ITEM = "net/minecraft/world/item/BlockItem"

# Forge 1.20.1 SRG names, checked against joined.tsrg and the official client mappings.
MATERIAL = {
    "m_284310_": "of", "m_284180_": "mapColor", "m_60999_": "requiresCorrectToolForDrops",
    "m_60913_": "strength", "m_60978_": "strength", "m_60918_": "sound",
    "m_280658_": "instrument", "m_280606_": "forceSolidOn", "m_60953_": "lightLevel",
}
COLORS = {
    "f_283743_": "COLOR_BLUE", "f_283748_": "COLOR_BROWN", "f_283750_": "COLOR_ORANGE",
    "f_283761_": "SAND", "f_283762_": "DIRT", "f_283765_": "COLOR_PINK",
    "f_283779_": "COLOR_LIGHT_GRAY", "f_283784_": "COLOR_GREEN", "f_283798_": "TERRACOTTA_RED",
    "f_283818_": "COLOR_GRAY", "f_283824_": "GRASS", "f_283825_": "WOOD",
    "f_283832_": "COLOR_YELLOW", "f_283843_": "TERRACOTTA_YELLOW", "f_283846_": "TERRACOTTA_CYAN",
    "f_283889_": "COLOR_PURPLE", "f_283895_": "TERRACOTTA_ORANGE", "f_283906_": "METAL",
    "f_283916_": "COLOR_LIGHT_GREEN", "f_283919_": "TERRACOTTA_WHITE", "f_283927_": "COLOR_BLACK",
}
SOUNDS = {
    "f_154654_": "AMETHYST", "f_154660_": "CALCITE", "f_154661_": "DRIPSTONE_BLOCK",
    "f_154677_": "DEEPSLATE", "f_222465_": "FROGLIGHT", "f_222466_": "FROGSPAWN",
    "f_244244_": "NETHER_WOOD", "f_271497_": "CHERRY_WOOD", "f_56718_": "BASALT",
    "f_56724_": "BONE_BLOCK", "f_56726_": "ANCIENT_DEBRIS", "f_56736_": "WOOD",
    "f_56740_": "GRASS", "f_56742_": "STONE", "f_56743_": "METAL",
    "f_56744_": "GLASS", "f_56745_": "WOOL",
}


def plain_branch(code, flag, methods):
    """Resolve the actual captured supplier, including a switch's default arm."""
    if len(code) < 5 or code[0] != ("ILOAD_0",) or code[1][0] != "SWITCH":
        return False
    _, fallback, *cases = code[1]
    dest = int(dict(zip(cases[::2], cases[1::2], strict=True)).get(flag, fallback))
    if (not 2 <= dest < len(code) - 2 or code[dest] != ("ALOAD_1",)
            or code[dest+1][0] != "CAPTURE" or code[dest+2] != ("ARETURN",)):
        return False
    target = code[dest+1][1:]
    body = methods.get(target, [])
    # Citadel's only special cases are for shulker boxes, outside our supported shapes.
    if target[2] == f"({HOLDER})L{CITADEL};":
        return body == [("NEW", CITADEL), ("DUP",), ("ALOAD_0",), *constructor(PROPS),
                        ("INVOKESPECIAL", CITADEL, "<init>", f"({HOLDER}L{PROPS};)V"), ("ARETURN",)]
    return (target[2] in {f"({HOLDER})L{BLOCK_ITEM};", f"({HOLDER})Lnet/minecraft/world/item/Item;"}
            and body == [("NEW", BLOCK_ITEM), ("DUP",), ("ALOAD_0",),
                         ("INVOKEVIRTUAL", HOLDER[1:-1], "get", "()Ljava/lang/Object;"), ("CHECKCAST",),
                         *constructor(PROPS), ("INVOKESPECIAL", BLOCK_ITEM, "<init>", f"(L{BLOCK};L{PROPS};)V"),
                         ("ARETURN",)])


def dispatchers(methods, blocks, items):
    for key, body in methods.items():
        if (key[2] != f"({STRING}{SUPPLIER}I){HOLDER}" or len(body) != 14
                or body[0][0] != "GETSTATIC" or body[5][0] != "GETSTATIC"
                or body[1:5] != [("ALOAD_0",), ("ALOAD_1",), REGISTER, ("ASTORE_3",)]
                or body[6:9] != [("ALOAD_0",), ("ILOAD_2",), ("ALOAD_3",)]
                or body[9][0] != "INVOKESTATIC" or body[9][3] != DISPATCH
                or body[10:] != [REGISTER, ("POP",), ("ALOAD_3",), ("ARETURN",)]):
            continue
        ns = blocks.get(body[0][1:])
        if (ns and items.get(body[5][1:]) == ns
                and all((f[1], "<constant>", f[2]) in methods for f in (body[0], body[5]))):
            yield key, (ns, methods.get(body[9][1:], []))


def property_wrapper_declarations(tables, blocks, items):
    """Find a real block holder when a separate item supplier captures extra metadata.

    The wrapper returns the result of registering the original block supplier.
    The extra typed object is used only to construct the separate item callback.
    This proves the block factory, not that the companion item is an ordinary block item.
    """
    wrappers = {}
    prefix = f"({STRING}{SUPPLIER}"
    suffix = f"){HOLDER}"
    for key, body in tables.items():
        desc = key[2]
        if not desc.startswith(prefix) or not desc.endswith(suffix) or len(body) != 15:
            continue
        prop = desc[len(prefix):-len(suffix)]
        if not prop.startswith("L") or not prop.endswith(";") or prop.count(";") != 1:
            continue
        if (body[0] != ("STATIC",) or body[1][0] != "GETSTATIC" or body[6][0] != "GETSTATIC"
                or body[2:6] != [("LOAD", "0"), ("LOAD", "1"), REGISTER, ("STORE", "3")]
                or body[7:10] != [("LOAD", "0"), ("LOAD", "3"), ("LOAD", "2")]
                or body[11:] != [REGISTER, ("POP",), ("LOAD", "3"), ("ARETURN",)]):
            continue
        capture = body[10]
        if (capture[:4] != ("LAMBDA", "get", f"({HOLDER}{prop}){SUPPLIER}", "STATIC")
                or capture[4:] not in tables):
            continue
        namespace = blocks.get(body[1][1:])
        if namespace and items.get(body[6][1:]) == namespace:
            wrappers[key] = namespace, prop
    for (owner, name, desc), body in tables.items():
        if (name, desc) != ("<clinit>", "()V") or body[:1] != [("STATIC",)]:
            continue
        for i, callback in enumerate(body):
            if i < 3 or callback[0] != "INVOKESTATIC" or callback[1:] not in wrappers:
                continue
            namespace, prop = wrappers[callback[1:]]
            key, source, extra = body[i-3:i]
            target = body[i+1] if i+1 < len(body) else ()
            if (key[0] == "STRING" and source[:4] == ("LAMBDA", "get", f"(){SUPPLIER}", "STATIC")
                    and source[4:] in tables and extra[0] == "GETSTATIC" and extra[3] == prop
                    and target[:2] == ("PUTSTATIC", owner) and target[3:] == (HOLDER,)):
                yield namespace, key[1], source[4:], False, None


def declarations(methods, blocks, items):
    direct = dict(dispatchers(methods, blocks, items))
    if not direct:
        return
    defaults = {}
    for key, code in methods.items():
        if (key[2] == PARAMS + HOLDER and len(code) == 5 and code[:2] == [("ALOAD_0",), ("ALOAD_1",)]
                and code[2][0] == "INT" and code[3][0] == "INVOKESTATIC" and code[3][1:] in direct
                and code[4] == ("ARETURN",)):
            defaults[key] = direct[code[3][1:]], code[2][1]
    for code in initializers(methods):
        for i, op in enumerate(code):
            if i < 2 or op[0] != "INVOKESTATIC":
                continue
            if op[1:] in defaults:
                (ns, choices), flag = defaults[op[1:]]
            elif op[1:] in direct and i >= 3 and code[i-1][0] == "INT":
                ns, choices = direct[op[1:]]
                flag = code[i-1][1]
                i -= 1
            else:
                continue
            key, factory = code[i-2:i]
            if key[0] == "STRING" and factory[0] == "SUPPLIER":
                yield ns, key[1], factory[1:], plain_branch(choices, flag, methods)
