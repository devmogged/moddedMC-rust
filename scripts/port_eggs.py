"""Resolve literal spawn eggs to registered entity holders and original layer colors."""

from collections import defaultdict

from port_classfile import class_members, constructor, initializers
from port_items import FORGE, NEO, PROPS, RARITY, registries
from port_spawns import resource

EGG = "net/minecraft/world/item/SpawnEggItem"
FORGE_EGG = "net/minecraftforge/common/ForgeSpawnEggItem"
ENTITY = "net/minecraft/world/entity/EntityType"
HOLDER = "Lnet/minecraftforge/registries/RegistryObject;"
SUPPLIER = "Ljava/util/function/Supplier;"
STRING = "Ljava/lang/String;"
ARGUMENTS = f"({STRING}{SUPPLIER})"
ARCH = "dev/architectury/registry/registries/"
ARCH_HOLDER = ARCH + "RegistrySupplier"
ARCH_TAB = f"L{ARCH}DeferredSupplier;"
INTERFACES = {SUPPLIER, f"L{ARCH_HOLDER};"}
HOLDERS = INTERFACES | {HOLDER, "Lnet/neoforged/neoforge/registries/DeferredHolder;"}
EGG_ARGS = f"{SUPPLIER}IIL{PROPS};"
HELPER_DESC = f"({STRING}{EGG_ARGS}){SUPPLIER}"
REGISTERS = {
    ("INVOKEVIRTUAL", FORGE, "register", ARGUMENTS + HOLDER),
    ("INVOKEVIRTUAL", NEO + "$Items", "register", ARGUMENTS + "Lnet/neoforged/neoforge/registries/DeferredItem;"),
    ("INVOKEVIRTUAL", NEO, "register", ARGUMENTS + "Lnet/neoforged/neoforge/registries/DeferredHolder;"),
}


def factory(code):
    """Only accept a complete egg constructor, including all item properties."""
    if len(code) < 10 or code[0][0] != "NEW" or code[1] != ("DUP",) or code[2][0] != "GETSTATIC":
        return
    owner, field = code[0][1], code[2]
    if owner == FORGE_EGG and field[3] == HOLDER:
        parameter, start = SUPPLIER, 3
    elif owner == EGG and field[3] in HOLDERS:
        invoke = "INVOKEINTERFACE" if field[3] in INTERFACES else "INVOKEVIRTUAL"
        if code[3:5] != [(invoke, field[3][1:-1], "get", "()Ljava/lang/Object;"), ("CHECKCAST", ENTITY)]:
            return
        parameter, start = f"L{ENTITY};", 5
    else:
        return
    if (code[start+2:start+5] != constructor(PROPS)
            or code[-2:] != [("INVOKESPECIAL", owner, "<init>", f"({parameter}IIL{PROPS};)V"), ("ARETURN",)]):
        return
    rarity = "common"
    if properties := code[start+5:-2]:
        if (len(properties) != 2 or properties[0][:2] != ("GETSTATIC", RARITY)
                or properties[0][2] not in {"COMMON", "UNCOMMON", "RARE", "EPIC"}
                or properties[0][3] != f"L{RARITY};"
                or properties[1] != ("INVOKEVIRTUAL", PROPS, "rarity", f"(L{RARITY};)L{PROPS};")):
            return
        rarity = properties[0][2].lower()
    return field[1:], code[start:start+2], rarity


def helper(ops, methods, registers):
    """Recognize a registration helper forwarding name, holder and two colors to a lambda."""
    if len(ops) != 6:
        return
    name, field, primary, secondary, group, invoke = ops
    if (name[0] != "STRING" or field[0] != "GETSTATIC" or field[3] != HOLDER
            or group[0] != "GETSTATIC" or group[3] != "Lnet/minecraft/resources/ResourceKey;"
            or invoke[0] != "INVOKESTATIC" or invoke[3] != f"({STRING}{HOLDER}II{group[3]})V"):
        return
    body = methods.get(invoke[1:], [])
    if (len(body) != 15 or body[0][0] != "GETSTATIC" or body[0][1:] not in registers
            or body[1] != ("ALOAD_0",) or body[2][0] != "EGG_NAME"
            or body[3:6] != [("ALOAD_1",), ("ILOAD_2",), ("ILOAD_3",)]
            or body[6][0] != "EGG_SUPPLIER" or body[7] not in REGISTERS
            or body[7][1] != FORGE or body[0][3] != f"L{FORGE};"
            or body[8] != ("ASTORE",) or body[9][0] != "GETSTATIC" or body[9][3] != "Ljava/util/Map;"
            or body[10:] != [("ALOAD",), ("ALOAD",), ("INVOKEINTERFACE", "java/util/Map", "put",
                              "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",), ("RETURN",)]):
        return
    creator = methods.get(body[6][1:])
    if creator != [("NEW", FORGE_EGG), ("DUP",), ("ALOAD_0",), ("ILOAD_1",), ("ILOAD_2",),
                   *constructor(PROPS), ("INVOKESPECIAL", FORGE_EGG, "<init>", f"({SUPPLIER}IIL{PROPS};)V"),
                   ("ARETURN",)]:
        return
    key = registers[body[0][1:]] + ":" + body[2][1].replace("$", name[1])
    return key, (field[1:], [primary, secondary], "common")


def forwarded_egg(code, index, methods, registers):
    """Prove a possibly platform-forwarded egg helper all the way to the item registry."""
    start = index
    tab = ("INVOKEVIRTUAL", PROPS, "arch$tab", f"({ARCH_TAB})L{PROPS};")
    if code[index-1] == tab:
        if code[index-2][0] != "GETSTATIC" or code[index-2][3] not in {ARCH_TAB, f"L{ARCH_HOLDER};"}:
            return
        start -= 2
    if start < 7 or code[start-3:start] != constructor(PROPS):
        return
    name, field, primary, secondary = code[start-7:start-3]
    if name[0] != "STRING" or field[0] != "GETSTATIC" or field[3] not in HOLDERS:
        return
    # Preserve the exact argument order across the optional platform bridge.
    body = methods.get(code[index][1:], [])
    prefix = [("STATIC",), *(("LOAD", str(i)) for i in range(5))]
    if (len(body) == 8 and body[:6] == prefix and body[-1] == ("ARETURN",)
            and body[6][0] == "INVOKESTATIC" and body[6][3] == HELPER_DESC):
        body = methods.get(body[6][1:], [])
    if len(body) != 9 or body[:6] != prefix or body[-1] != ("ARETURN",):
        return
    capture, call = body[6:8]
    if (capture[:4] != ("LAMBDA", "get", f"({EGG_ARGS}){SUPPLIER}", "STATIC")
            or capture[6] != f"({EGG_ARGS})L{EGG};" or call[0] != "INVOKESTATIC"
            or call[3] != ARGUMENTS + SUPPLIER):
        return
    route = methods.get(call[1:], [])
    if (len(route) != 6 or route[0] != ("STATIC",) or route[1][0] != "GETSTATIC"
            or route[1][1:] not in registers or route[2:4] != [("LOAD", "0"), ("LOAD", "1")]
            or route[4] not in REGISTERS or route[1][3] != f"L{route[4][1]};" or route[5] != ("ARETURN",)):
        return
    key = registers[route[1][1:]] + ":" + name[1]
    if methods.get(capture[4:]) != [
            ("STATIC",), ("NEW", EGG), ("DUP",), ("LOAD", "0"),
            ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", ENTITY), ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "3"),
            ("INVOKESPECIAL", EGG, "<init>", f"(L{ENTITY};IIL{PROPS};)V"), ("ARETURN",)]:
        return key, None
    return key, (field[1:], [primary, secondary], "common")


def declarations(methods):
    registers = {field: ns for field, ns in registries(methods, "ITEM").items()
                 if (field[0], "<register>", field[1]) in methods}
    for init in initializers(methods):
        for op in init:
            # Static initialization may call a straight-line group of registrations.
            if op[0] == "INVOKESTATIC" and op[3] == "()V":
                yield from entries(methods.get(op[1:], []), methods, registers)
        yield from entries(init, methods, registers)


def entries(code, methods, registers):
    for index, op in enumerate(code):
        if op in REGISTERS and index >= 3:
            reg, name, supplier = code[index-3:index]
            if (reg[0] != "GETSTATIC" or reg[1:] not in registers or reg[3] != f"L{op[1]};"
                    or name[0] != "STRING" or supplier[0] != "SUPPLIER"):
                continue
            key = registers[reg[1:]] + ":" + name[1]
            definition = factory(methods.get(supplier[1:], []))
            yield key, definition, supplier[1] if definition is not None else None
        elif op[0] == "INVOKESTATIC" and index >= 5:
            if op[3] == HELPER_DESC:
                if entry := forwarded_egg(code, index, methods, registers):
                    yield (*entry, None)
            elif entry := helper(code[index-5:index+1], methods, registers):
                yield (*entry, None)


def analyze(methods, holders, hashes=None):
    by_id = defaultdict(list)
    for key, definition, supplier_owner in declarations(methods):
        if resource(key):
            by_id[key].append((definition, supplier_owner))
    result = {}
    shadows = class_members(hashes).numeric_shadows if hashes else ()
    for key, definitions in by_id.items():
        if len(definitions) != 1 or definitions[0][0] is None:
            continue
        definition, supplier_owner = definitions[0]
        field, colors, rarity = definition
        # java.awt.Color.getRGB() includes opaque alpha in the signed high byte.
        if field not in holders or any(op[0] != "INT" or not -0x1000000 <= int(op[1]) <= 0xffffff for op in colors):
            continue
        result[key] = dict(entity=holders[field], colors=[int(c[1]) & 0xffffff for c in colors], rarity=rarity)
        # The direct supplier's base body is evidence, not proof of a
        # numeric versioned replacement. Forwarded helpers are separate.
        if supplier_owner in shadows and ("class", supplier_owner + ".class") in hashes:
            result[key]["versioned_supplier"] = supplier_owner
    return result
