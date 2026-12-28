"""Extract reviewed menu sizes, item grids and atlas regions from JVM class files."""

import argparse
import hashlib
import json
import math
import re
from pathlib import Path

import port_menu_slots
from port_classfile import (
    dense_array_rows,
    method_parameters,
    owner_method_items,
    parameter_slots,
    reuse_registration_process,
    straight_line,
)
from port_inventory_widths import (
    HANDLER,
    HANDLER_IFACE,
    HANDLER_VIEW,
    MC_ITEM,
    MC_LIST,
    MC_RANDOM_CONTAINER,
    MC_SIMPLE_CONTAINER,
    RS_API,
    RS_CONTAINER,
    RS_FACTORY,
    RS_FILTER,
    RS_KEY,
    RS_RESOURCE,
    RS_ROOT,
    SMART_CONTAINER,
    SMART_INVENTORY,
    SMART_STACKS,
    SYNCED_BE,
    anonymous_item_handler_width,
    assigned_width,
    bounded_width,
    class_name,
    constructor_width,
    direct_parent,
    fixed_handler,
    inventory_limit,
    inventory_limit_rules,
    inventory_limit_sources,
    logical_empty_list_width,
    one_constructor,
    resource_array_pair_width,
    smart_inventory_pair_width,
    straight_constructor,
    unique_width_assignment,
    width_pair_rule,
    width_rules,
    width_sources,
)
from port_items import Registrations, method_groups
from port_jar import MAX_MEMBER, Release, changed_files, decode, safe_path, sibling_release_path, write_files
from port_screen_art import pair, png_size, texture
from port_table import Table, Value

OUTPUT = "src/release_layouts.rs"
SUPER = ("(Lnet/minecraft/world/inventory/AbstractContainerMenu;"
         "Lnet/minecraft/world/entity/player/Inventory;Lnet/minecraft/network/chat/Component;II)V")
VANILLA = "net/minecraft/client/gui/screens/inventory/AbstractContainerScreen"
DEFAULT = SUPER.removesuffix("II)V") + ")V"


def screen(methods, owner):
    constructors = [code for _, code in owner_method_items(methods, owner, "<init>")]
    parent = next((key[2] for key, _ in owner_method_items(methods, owner, "<type>")), None)
    if len(constructors) == 1:
        code, = constructors
        prefix = [("INSTANCE",)] + [("LOAD", str(i)) for i in range(4)]
        if (parent == VANILLA and code[:6] == prefix + [("INVOKESPECIAL", parent, "<init>", DEFAULT)]
                and not any(op[0] == "PUTFIELD" and op[2] in ("imageWidth", "imageHeight")
                            for _, body in owner_method_items(methods, owner) for op in body)):
            return [176, 166]  # The three-argument AbstractContainerScreen constructor.
        if (len(code) >= 8 and code[:5] == prefix and code[5][0] == code[6][0] == "INT"
                and code[7] == ("INVOKESPECIAL", parent, "<init>", SUPER)):
            width, height = int(code[5][1]), int(code[6][1])
            if 176 <= width <= 512 and 100 <= height <= 640:
                return [width, height]
    raise ValueError(f"{owner}: expected a single screen constructor with literal width and height")


def enum_entries(methods, rule, *, table_factory=Table):
    owner = rule["owner"]
    table = table_factory(dict(owner_method_items(methods, owner)))
    desc = f"L{owner};"
    if table.parents.get(owner) != "java/lang/Enum":
        raise ValueError(f"{owner}: expected an enum")
    table.initialize(owner)
    table.sealed = True
    values = table.method((owner, "values", f"()[{desc}"), [])
    names = rule["variants"]
    if not isinstance(values, list) or len(values) != len(names):
        raise ValueError(f"{owner}: review new or retired enum entries")
    for index, (name, value) in enumerate(zip(names, values, strict=True)):
        if (not isinstance(value, Value) or value.kind != owner or value.ordinal != index or value.data != name
                or table.statics.get((owner, name, desc)) is not value):
            raise ValueError(f"{owner}.{name}: review enum binding or order")
        yield name, table, value


def grids(methods, rule):
    result = {}
    for name, table, value in enum_entries(methods, rule):
        dims = [table.method((value.kind, rule[key], "()I"), [value]) for key in ("columns", "rows")]
        if any(type(n) is not int or n < 1 for n in dims) or dims[0] > 28 or dims[1] > 35:
            raise ValueError(f"{value.kind}.{name}: unsupported grid {dims}")
        result[name] = dims
    return result


def sprite_atlas(rule):
    if (not isinstance(rule, dict) or rule.keys() != {"owner", "u", "v", "atlas", "variants", "regions"}
            or not all(isinstance(rule[k], str) for k in ("u", "v", "atlas"))
            or not isinstance(rule["variants"], list) or not 1 <= len(rule["variants"]) <= 256
            or not all(isinstance(n, str) and re.fullmatch(r"[A-Z][A-Z0-9_]*", n) for n in rule["variants"])
            or len(set(rule["variants"])) != len(rule["variants"])
            or not isinstance(rule["regions"], dict) or not rule["regions"]
            or not rule["regions"].keys() <= set(rule["variants"])):
        raise ValueError("expected sprite enum, atlas, coordinate getters and reviewed regions")
    namespace, _, path = rule["atlas"].partition(":")
    return texture(namespace, path)


def sprites(methods, rule, atlas):
    if not atlas or not all(1 <= dim <= 4096 for dim in atlas):
        raise ValueError(f"{rule['atlas']}: missing or oversized sprite atlas")
    result = {}
    for name, table, value in enum_entries(methods, rule):
        if name not in rule["regions"]:
            continue
        size = pair(rule["regions"][name], 1)
        uv = [table.method((value.kind, rule[key], "()I"), [value]) for key in ("u", "v")]
        if any(type(n) is not int or n < 0 or n + extent > bound
               for n, extent, bound in zip(uv, size, atlas, strict=True)):
            raise ValueError(f"{value.kind}.{name}: sprite outside atlas")
        result["ICON_" + name] = uv + size
    return result


BASE_SCROLL = "com/simibubi/create/foundation/blockEntity/behaviour/scrollValue/ScrollValueBehaviour"
KINETIC_SCROLL = "com/simibubi/create/content/kinetics/motor/KineticScrollValueBehaviour"


def scroll_spec(methods, rule):
    """Bind only a constructed, configured and installed behaviour, never just a NEW or label."""
    owner, member, behaviour = (rule[k] for k in ("owner", "field", "behaviour"))
    method = methods.get((owner, "addBehaviours", "(Ljava/util/List;)V"), [])
    writes = {op[1:] for op in method if op[:3] == ("PUTFIELD", owner, member)}
    if len(writes) != 1 or next(iter(writes))[2] not in {"L"+behaviour+";", "L"+BASE_SCROLL+";"}:
        raise ValueError(f"{owner}.{member}: incompatible assigned field type")
    field = writes.pop()
    get = ("GETFIELD", *field)
    put = ("PUTFIELD", *field)
    def one(seq, op):
        if seq.count(op) != 1:
            raise ValueError(f"{owner}.{member}: expected one {op}")
        return seq.index(op)
    start, end = one(method, ("NEW", behaviour)), one(method, put)
    component = "net/minecraft/network/chat/Component"
    smart = "com/simibubi/create/foundation/blockEntity/SmartBlockEntity"
    transform = BASE_SCROLL.split("/scrollValue/")[0] + "/ValueBoxTransform"
    signature = f"(L{component};L{smart};L{transform};)V"
    translated = [("STRING", rule["title"]), ("INT", "0"), ("ARRAY", "java/lang/Object"),
                  ("INVOKESTATIC", "com/simibubi/create/foundation/utility/CreateLang", "translateDirect",
                   "(Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;")]
    if (end <= start or method[end-1] != ("INVOKESPECIAL", behaviour, "<init>", signature)
            or not any(method[i:i+len(translated)] == translated for i in range(start,end))):
        raise ValueError(f"{owner}: unidentified behaviour construction")
    n = one([tuple(method[i:i+3]) for i in range(len(method))],
            (get, ("INVOKEINTERFACE", "java/util/List", "add", "(Ljava/lang/Object;)Z"), ("POP",)))
    if n <= end or get in method[n+1:] or method[n-2:n] != [("LOAD", "1"), ("LOAD", "0")]:
        raise ValueError(f"{owner}: behaviour is not installed in supplied list")
    spans = []
    for i in range(end+1, n):
        if method[i] == get:
            j = i + 1
            while j < n and method[j][0] not in ("POP", "PUTFIELD"):
                j += 1
            spans.append(method[i+1:j+1])
    default = None
    wrench = False
    bounds = None
    for span in spans:
        terminal = span[-1]
        if terminal[0] == "PUTFIELD" and terminal[1] in (behaviour, BASE_SCROLL) and terminal[2:] == ("value", "I"):
            value = span[:-1]
            if len(value) == 2 and value[0] == ("LOAD","0") and value[1][:2] == ("INVOKEVIRTUAL",owner) and value[1][3] == "()I":
                body = methods.get((owner, value[1][2], "()I"), [])
                if len(body) == 3 and body[0] == ("INSTANCE",) and body[-1] == ("IRETURN",):
                    value = body[1:2]
            if len(value) != 1 or value[0][0] != "INT" or default is not None:
                raise ValueError(f"{owner}: unknown or repeated initial value")
            default = int(value[0][1])
        elif len(span) >= 2 and terminal == ("POP",) and span[-2][0] == "INVOKEVIRTUAL" and span[-2][1] in (BASE_SCROLL, behaviour):
            name, args = span[-2][2], span[:-2]
            if name == "requiresWrench" and not args and not wrench:
                wrench = True
            elif name == "withCallback" and len(args) == 2 and args[0] == ("LOAD","0") and args[1][0] == "LAMBDA":
                pass  # the port owns this callback; it is not generated.
            elif name == "between" and bounds is None and span[-2][3].startswith("(II)"):
                bounds = args
            else:
                raise ValueError(f"{owner}: unsupported scroll operation {name}")
        else:
            raise ValueError(f"{owner}: unsupported configured scroll behaviour")
    if default is None:
        raise ValueError(f"{owner}: missing initial value")
    limit = rule["limit"]
    if type(limit) is int:
        if (len(bounds or []) != 3 or bounds[0][0] != "LOAD" or bounds[2] != bounds[0]
                or bounds[1] != ("INEG",) or method.count(("STORE", bounds[0][1])) != 1
                or method[method.index(("STORE", bounds[0][1]))-1] != ("INT", str(limit))):
            raise ValueError(f"{owner}: changed literal signed bounds")
    elif isinstance(limit, list):
        root, member = limit
        box = "net/neoforged/neoforge/common/ModConfigSpec$IntValue"
        get_limit = [("GETSTATIC",root,member,"L"+box+";"),("INVOKEVIRTUAL",box,"get","()Ljava/lang/Object;"),
                     ("CHECKCAST","java/lang/Integer"),("INVOKEVIRTUAL","java/lang/Integer","intValue","()I")]
        expected = (get_limit+[("INEG",)] if behaviour == KINETIC_SCROLL else [("INT","0")])+get_limit
        if bounds != expected:
            raise ValueError(f"{owner}: unknown or asymmetric setting bounds")
    elif limit != "owner" or bounds is not None or behaviour in (BASE_SCROLL, KINETIC_SCROLL):
        raise ValueError(f"{owner}: expected an owner-updated board")
    if behaviour in (BASE_SCROLL, KINETIC_SCROLL):
        signed = behaviour == KINETIC_SCROLL
        key, board = ("Speed", 256) if signed else ("Settings", None)
    else:
        # A custom provider is not automatically equivalent to the Create kinetic class.
        read = next((body for _, body in owner_method_items(methods, behaviour, "getValueSettings")), [])
        simple = [op[0] for op in read]
        if (simple != ["INSTANCE","NEW","DUP","LOAD","GETFIELD","IFGE","INT","GOTO","INT","LOAD",
                       "GETFIELD","INVOKESTATIC","INVOKESPECIAL","ARETURN"]
                or read[6:9:2] != [("INT","0"),("INT","1")]
                or read[4] != ("GETFIELD",behaviour,"value","I") or read[10] != read[4]
                or read[11] != ("INVOKESTATIC","java/lang/Math","abs","(I)I")):
            raise ValueError(f"{owner}: not the released signed custom provider")
        keys = methods.get((behaviour,"getClipboardKey","()Ljava/lang/String;"), [])
        if len(keys)!=3 or keys[1][0]!="STRING" or keys[2]!=("ARETURN",):
            raise ValueError(f"{owner}: unsupported clipboard key")
        make = next((body for _, body in owner_method_items(methods, behaviour, "createBoard")), [])
        select = next((body for _, body in owner_method_items(methods, behaviour, "setValueSettings")), [])
        maximum = ("GETFIELD", behaviour, "max", "I")
        board_tail = [("LOAD","0"), maximum, ("LOAD","0"), maximum, ("INT","8"), ("IDIV",)]
        settings = BASE_SCROLL.split("/scrollValue/")[0] + "/ValueSettingsBehaviour$ValueSettings"
        setter = [("LOAD","0"), ("LOAD","2"), ("INVOKEVIRTUAL",settings,"row","()I"), ("IFNE","20"),
                  ("LOAD","4"), ("INEG",), ("GOTO","21"), ("LOAD","4"),
                  ("INVOKEVIRTUAL",behaviour,"setValue","(I)V"), ("RETURN",)]
        if (not any(make[j:j+len(board_tail)] == board_tail for j in range(len(make)))
                or select[:6] != [("INSTANCE",),("INT","1"),("LOAD","2"),
                                  ("INVOKEVIRTUAL",settings,"value","()I"),
                                  ("INVOKESTATIC","java/lang/Math","max","(II)I"),("STORE","4")]
                or select[-len(setter):] != setter):
            raise ValueError(f"{owner}: custom setter or range is not supported")
        # The tier remains owner-resolved, but both bounds must come from the
        # same variant getter; an offset, fixed minimum or asymmetric cap is not equivalent.
        tick = methods.get((owner,"tick","()V"), [])
        update = [i for i,op in enumerate(tick) if op == ("INVOKEVIRTUAL",behaviour,"betweenValidated","(II)V")]
        if len(update)!=1 or update[0]<10:
            raise ValueError(f"{owner}: missing live variant bounds")
        window=tick[update[0]-10:update[0]]
        if (window[0]!=get or window[1]!=("LOAD","0") or window[2][:2]!=("GETFIELD",owner)
                or window[3][0]!="INVOKEINTERFACE" or window[3][-1]!="()F"
                or window[4:7]!=[("FNEG",),("F2I",),("LOAD","0")]
                or window[7:9]!=window[2:4] or window[9]!=("F2I",)):
            raise ValueError(f"{owner}: unsupported dynamic signed bounds")
        key, board, signed = keys[1][1], None, True
    return dict(default=default, wrench=wrench, signed=signed, key=key, board=board, limit=limit)


NF_CAP = "net/neoforged/neoforge/capabilities/"
NF_ITEMS = "net/neoforged/neoforge/items/"
INV_WRAPPER = NF_ITEMS + "wrapper/InvWrapper"
COMBINED = NF_ITEMS + "wrapper/CombinedInvWrapper"
STACK = "Lnet/minecraft/world/item/ItemStack;"
ITEM_HANDLER = "L" + NF_ITEMS + "IItemHandler;"
MODIFIABLE = NF_ITEMS + "IItemHandlerModifiable"
DIRECTION = "Lnet/minecraft/core/Direction;"
TAGKEY = "Lnet/minecraft/tags/TagKey;"


def unsided_wrapper(methods, rule):
    """Follow the registered unsided NeoForge provider to its actual backing banks."""
    owner, entry, field = rule["registration"]
    wrapper = rule["wrapper"]
    def need(condition):
        if not condition:
            raise ValueError(f"{owner}: unrecognized machine inventory capability")
    def one(cls, name):
        bodies = [v for _, v in owner_method_items(methods, cls, name)]
        need(len(bodies) == 1)
        return bodies[0]
    load = lambda i: ("LOAD", str(i))
    init = ("INVOKESPECIAL", wrapper, "<init>", f"(L{owner};)V")
    entity = "net/minecraft/world/level/block/entity/BlockEntityType"
    entry_type = "com/tterrag/registrate/util/entry/BlockEntityEntry"
    cap, provider, ev = (NF_CAP + n for n in ("BlockCapability", "ICapabilityProvider", "RegisterCapabilitiesEvent"))
    reg = one(owner, "registerCapabilities")
    need(len(reg) == 9 and reg[:6] == [
        ("STATIC",), load(0), ("GETSTATIC", NF_CAP + "Capabilities$ItemHandler", "BLOCK", f"L{cap};"),
        ("GETSTATIC", entry, field, f"L{entry_type};"), ("INVOKEVIRTUAL", entry_type, "get", "()Ljava/lang/Object;"),
        ("CHECKCAST", entity)] and reg[-2:] == [("INVOKEVIRTUAL", ev, "registerBlockEntity",
        f"(L{cap};L{entity};L{provider};)V"), ("RETURN",)])
    callback = reg[6]
    need(len(callback) == 7 and callback[:5] == ("LAMBDA", "getCapability", f"()L{provider};", "STATIC", owner) and
         callback[-1].endswith(DIRECTION + ")" + ITEM_HANDLER))
    body = methods.get((owner, callback[5], callback[6]), [])
    if callback[6] == f"(L{owner};{DIRECTION}){ITEM_HANDLER}":
        prefix = [("STATIC",), load(0)]
    else:
        parent = next((key[2] for key, _ in owner_method_items(methods, owner, "<type>")), "")
        need(callback[6] == f"(L{parent};{DIRECTION}){ITEM_HANDLER}")
        prefix = [("STATIC",), load(0), ("CHECKCAST", owner)]
    need(len(body) == len(prefix)+2 and body[:-2] == prefix and body[-1] == ("ARETURN",)
         and body[-2][:2] == ("GETFIELD", owner) and body[-2][-1] == ITEM_HANDLER)
    put = ("PUTFIELD", *body[-2][1:])
    ctor = one(owner, "<init>")
    # A conditional initializer can leave getCapability returning null on an
    # otherwise valid instance. Only straight-line constructors prove this.
    need(ctor.count(put) == 1 and ctor[-1:] == [("RETURN",)] and
         not any(op[0] in {"?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"} or op[0].startswith(("IF", "GOTO", "JSR", "RET"))
                 for op in ctor[:-1]))
    i = ctor.index(put)
    need(ctor[i-5:i] == [load(0), ("NEW", wrapper), ("DUP",), load(0), init])
    need(sum(body.count(put) for _, body in owner_method_items(methods, owner)) == 1)
    return wrapper


def literal_slots(methods, owner, field, width):
    # Read an immutable literal int array with exact order and no executed branches.
    init = methods.get((owner, "<clinit>", "()V"), ())
    put = ("PUTSTATIC", *field)
    decl = methods.get((owner, "<fields>", "-"), ())
    error = ValueError(f"{owner}.{field[1]}: not a bounded static final slot array")
    if (field[0] != owner or field[2] != "[I" or ("STATIC", field[1], "[I") not in decl
            or init.count(put) != 1 or init[:1] != [("STATIC",)] or init[-1:] != [("RETURN",)]
            or any(op[0].startswith(("IF", "GOTO", "JSR", "TABLESWITCH", "LOOKUPSWITCH"))
                   or op[0] in {"ATHROW", "RET", "?", "AASTORE"} for op in init)):
        raise error
    at = init.index(put)
    first = next((i for i in reversed(range(2, at)) if init[i] == ("INT_ARRAY",)), 0)
    if not first or init[first - 1][0] != "INT":
        raise error
    count = int(init[first - 1][1])
    if not (1 <= count <= width) or at - first != 1 + 4 * count:
        raise error
    selected = dense_array_rows(init, first + 1, count, 1, [("IASTORE",)])
    if selected is None:
        raise error
    rows, _ = selected
    slots = []
    for (value,) in rows:
        if value[0] != "INT" or not 0 <= int(value[1]) < width or int(value[1]) in slots:
            raise error
        slots.append(int(value[1]))
    return slots


def worldly_machine(methods, rule, widths):
    # Validate the released WorldlyContainer guarded facing dispatch and access methods.
    owner = rule["owner"]
    facing, registration = rule["facing"], rule["registration"]
    bank = rule["bank"]
    width = constructor_width(methods, widths[bank])
    dr, state = DIRECTION[1:-1], "net/minecraft/world/level/block/state/BlockState"
    prop = "net/minecraft/world/level/block/state/properties"
    cap = "net/minecraftforge/registries/RegistryObject"
    load = lambda i: ("LOAD", str(i))
    get = lambda n, d: methods.get((owner, n, d), [])
    read = lambda i: ("GETSTATIC", owner, body[i][2], "[I")
    error = ValueError(f"{owner}: review rotated WorldlyContainer admission")
    parents = [ops for _, ops in owner_method_items(methods, owner, "<type>")]
    body = get("m_7071_", f"({DIRECTION})[I")
    if (len(body) != 32 or any(len(body[i]) != 4 for i in (4, 22, 28, 30))
            or not any(("IMPLEMENTS", "net/minecraft/world/WorldlyContainer") in ops for ops in parents)):
        raise error
    state_get = ("INVOKEVIRTUAL", owner, "m_58900_", f"()L{state};")
    if body != [
        ("INSTANCE",), load(1), ("GETSTATIC", dr, "DOWN", DIRECTION), ("IF_ACMPNE", "5"), read(4),
        ("ARETURN",), load(0), state_get,
        ("INVOKEVIRTUAL", state, "m_60734_", "()Lnet/minecraft/world/level/block/Block;"),
        ("GETSTATIC", *registration, f"L{cap};"), ("INVOKEVIRTUAL", cap, "get", "()Ljava/lang/Object;"),
        ("IF_ACMPNE", "29"), load(0), state_get, ("GETSTATIC", *facing, f"L{prop}/DirectionProperty;"),
        ("INVOKEVIRTUAL", state, "m_61143_", f"(L{prop}/Property;)Ljava/lang/Comparable;"),
        ("CHECKCAST", dr), ("STORE", "2"),
        load(1), load(2), ("INVOKEVIRTUAL", dr, "m_122427_", "()" + DIRECTION), ("IF_ACMPNE", "23"),
        read(22), ("ARETURN",),
        load(1), load(2), ("INVOKEVIRTUAL", dr, "m_122428_", "()" + DIRECTION), ("IF_ACMPNE", "29"),
        read(28), ("ARETURN",), read(30), ("ARETURN",),
    ]:
        raise error
    sided = f"(I{STACK}{DIRECTION})Z"
    placement = f"(I{STACK})Z"
    recipe = rule["recipe"]
    if (get("m_7155_", sided) != [("INSTANCE",), load(0), load(1), load(2),
            ("INVOKEVIRTUAL", owner, "m_7013_", placement), ("IRETURN",)]
            or get("m_7157_", sided) != [("INSTANCE",), ("INT", "1"), ("IRETURN",)]):
        raise error
    down, cw, ccw, default = [literal_slots(methods, owner, read(i)[1:], width) for i in (4, 22, 28, 30)]
    if (len(down) != 2 or not all(len(bank) == 1 for bank in (cw, ccw, default))
            or len(set(down + cw + ccw + default)) != width or default != [0]):
        raise error
    if get("m_7013_", placement) != [
        ("INSTANCE",), load(1), ("IFNE", "7"), load(0), load(2),
        ("INVOKEVIRTUAL", owner, recipe, f"({STACK})Ljava/util/Optional;"),
        ("INVOKEVIRTUAL", "java/util/Optional", "isPresent", "()Z"), ("IFEQ", "15"),
        load(1), ("INT", str(down[0])), ("IF_ICMPEQ", "15"), load(1), ("INT", str(down[1])),
        ("IF_ICMPEQ", "15"), ("INT", "1"), ("GOTO", "16"), ("INT", "0"), ("IRETURN",),
    ]:
        raise error
    return dict(worldly=dict(bottom=down, clockwise=cw, counterclockwise=ccw, ordinary=default,
                             recipe_slot=default[0]), output=bank)


def saved_bank(methods, width):
    # Tie the read and write to the same runtime field proven by constructor extraction.
    owner, field = width.get("field", width.get("store"))[:2]
    tag = "net/minecraft/nbt/CompoundTag"
    lookup = "Lnet/minecraft/core/HolderLookup$Provider;"
    string = "Ljava/lang/String;"
    tag_ref = f"L{tag};"
    list_tag = "Lnet/minecraft/nbt/ListTag;"
    load = lambda n: ("LOAD", str(n))
    old = width.get("kind") == "fixed_empty_list"
    ordered = width.get("kind") == "forwarded_container"
    descriptor = f"({tag_ref})V" if old else f"({tag_ref}{lookup}Z)V"
    save = methods.get((owner, "m_183515_" if old else "write", descriptor), [])
    read = methods.get((owner, "m_142466_" if old else "read", descriptor), [])
    invalid = ValueError(f"{owner}.{field}: unverified saved inventory bank")
    if not save or not read:
        raise invalid

    def site(body, pattern):
        found = []
        for i in range(len(body) - len(pattern) + 1):
            window = body[i:i + len(pattern)]
            if all(expected == observed or expected is None and len(observed) == 2 and observed[0] == "STRING"
                   for expected, observed in zip(pattern, window)):
                found.append((i, next((op[1] for op, check in zip(window, pattern) if check is None), None)))
        if len(found) != 1:
            raise invalid
        idx, key = found[0]
        if any(op[0].startswith(("IF", "GOTO", "JSR", "RET", "TABLESWITCH", "LOOKUPSWITCH"))
               or op[0] in {"ATHROW", "?"} for op in body[1:idx]):
            raise invalid
        if any(op[0].startswith(("IF", "GOTO")) and (len(op) != 2 or not op[1].isdigit() or int(op[1]) < idx)
               for op in body[idx + len(pattern):]):
            raise invalid
        if key is not None and (not re.fullmatch(r"[A-Za-z][A-Za-z0-9_]{0,63}", key)
                                or body.count(("STRING", key)) != 1):
            raise invalid
        return key

    if old:
        nn = "Lnet/minecraft/core/NonNullList;"
        helper = "net/minecraft/world/ContainerHelper"
        value = ("GETFIELD", owner, field, nn)
        site(save, [load(1), load(0), value, ("INT", "1"),
                    ("INVOKESTATIC", helper, "m_18976_", f"({tag_ref}{nn}Z){tag_ref}"), ("POP",)])
        site(read, [load(1), load(0), value,
                    ("INVOKESTATIC", helper, "m_18980_", f"({tag_ref}{nn})V")])
        return dict(layout="vanilla_slots", key="Items")

    storage = "net/minecraft/world/SimpleContainer" if ordered else NF_ITEMS + "ItemStackHandler"
    value = ("GETFIELD", owner, field, f"L{storage};")
    put = ("INVOKEVIRTUAL", tag, "put", f"({string}Lnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;")
    writer = "createTag" if ordered else "serializeNBT"
    output = list_tag if ordered else tag_ref
    save_key = site(save, [load(1), None, load(0), value, load(2),
                          ("INVOKEVIRTUAL", storage, writer, f"({lookup}){output}"), put, ("POP",)])
    if ordered:
        # Standard Java 1.21.1 ClassFile spelling for Tag.TAG_COMPOUND, kept on the list lookup.
        read_key = site(read, [load(0), value, load(1), None, load(1), ("POP",), ("INT", "10"),
                              ("INVOKEVIRTUAL", tag, "getList", f"({string}I){list_tag}"), load(2),
                              ("INVOKEVIRTUAL", storage, "fromTag", f"({list_tag}{lookup})V")])
    else:
        read_key = site(read, [load(0), value, load(2), load(1), None,
                              ("INVOKEVIRTUAL", tag, "getCompound", f"({string}){tag_ref}"),
                              ("INVOKEVIRTUAL", storage, "deserializeNBT", f"({lookup}{tag_ref})V")])
    if read_key != save_key:
        raise invalid
    return dict(layout="ordered" if ordered else "handler", key=save_key)


def machine_output(methods, rule, widths):
    if "worldly" in rule:
        return worldly_machine(methods, rule["worldly"], widths)
    owner = rule["registration"][0]
    wrapper = unsided_wrapper(methods, rule)
    def need(condition):
        if not condition:
            raise ValueError(f"{owner}: unrecognized machine inventory banks")
    def one(cls, name):
        bodies = [v for _, v in owner_method_items(methods, cls, name)]
        need(len(bodies) == 1)
        return bodies[0]
    load = lambda i: ("LOAD", str(i))
    w = lambda kind, name, desc: (kind, wrapper, name, desc)
    # Only the two actual wrapper contracts below; unknown methods may override inherited admission.
    def declared(cls):
        return {key[1] for key, _ in owner_method_items(methods, cls) if not key[1].startswith("<")}
    wrapper_ctor = one(wrapper, "<init>")
    keys = rule["banks"]
    fields = [widths[k].get("field", widths[k].get("store"))[:2] for k in keys]
    parent = next((key[2] for key, _ in owner_method_items(methods, wrapper, "<type>")), "")
    if parent == COMBINED:
        need(len(keys) == 2 and all(c == owner for c,f in fields)
             and declared(wrapper) == {"isItemValid","insertItem","extractItem"})
        handler = "L" + NF_ITEMS + "ItemStackHandler;"
        bank = [("GETFIELD", c, f, handler) for c,f in fields]
        outer = ("GETFIELD", wrapper, "this$0", f"L{owner};")
        need(wrapper_ctor == [("INSTANCE",), load(0), load(1), ("PUTFIELD", *outer[1:]),
            load(0), ("INT","2"), ("ARRAY", MODIFIABLE), ("DUP",), ("INT","0"), load(1), bank[0],
            ("AASTORE",), ("DUP",), ("INT","1"), load(1), bank[1], ("AASTORE",),
            ("INVOKESPECIAL", COMBINED, "<init>", f"([L{MODIFIABLE};)V"), ("RETURN",)])
        def guard(b):
            return [("INSTANCE",), load(0), outer, bank[b], load(0), load(0), load(1),
                    w("INVOKEVIRTUAL","getIndexForSlot","(I)I"),
                    w("INVOKEVIRTUAL","getHandlerFromIndex",f"(I)L{MODIFIABLE};"), ("IF_ACMPNE","11")]
        valid = f"(I{STACK})Z"
        # Recipe execution stays native; do not promote arbitrary predicates to an unfiltered inventory.
        need(one(wrapper,"isItemValid") == guard(1) + [("INT","0"),("IRETURN",),load(0),outer,load(2),
            ("INVOKEVIRTUAL",owner,rule.get("recipe"),f"({STACK})Z"),("IFEQ","23"),load(0),load(1),load(2),
            ("INVOKESPECIAL",COMBINED,"isItemValid",valid),("IFEQ","23"),("INT","1"),("GOTO","24"),("INT","0"),("IRETURN",)])
        need(one(wrapper,"insertItem") == guard(1) + [load(2),("ARETURN",),load(0),load(1),load(2),
            w("INVOKEVIRTUAL","isItemValid",valid),("IFNE","18"),load(2),("ARETURN",),load(0),load(1),load(2),load(3),
            ("INVOKESPECIAL",COMBINED,"insertItem",f"(I{STACK}Z){STACK}"),("ARETURN",)])
        need(one(wrapper,"extractItem") == guard(0) + [("GETSTATIC",STACK[1:-1],"EMPTY",STACK),("ARETURN",),
            load(0),load(1),load(2),load(3),("INVOKESPECIAL",COMBINED,"extractItem",f"(IIZ){STACK}"),("ARETURN",)])
        return dict(skip=keys[0], output=keys[1])
    need(parent == INV_WRAPPER and len(keys) == 1 and not declared(wrapper))
    cls, attr = fields[0]
    need(widths[keys[0]].get("kind") == "forwarded_container" and "item_tag_enum" in rule)
    delegate, enum = widths[keys[0]]["delegate"], rule["item_tag_enum"]
    need((owner,"<type>",cls) in methods and
         (delegate,"<type>","net/minecraft/world/SimpleContainer") in methods and declared(delegate) == {"canPlaceItem"})
    need(wrapper_ctor == [("INSTANCE",),load(0),load(1),("GETFIELD", owner, attr, "Lnet/minecraft/world/SimpleContainer;"),
         ("INVOKESPECIAL",INV_WRAPPER,"<init>","(Lnet/minecraft/world/Container;)V"),("RETURN",)])
    gate = one(delegate,"canPlaceItem")
    need(len(gate)==6 and gate[:2]==[("INSTANCE",),load(2)] and gate[2][:2]==("GETSTATIC",enum)
         and gate[2][-1]==f"L{enum};" and gate[3][:2]==("GETFIELD",enum) and gate[3][-1]==TAGKEY
         and gate[4:]==[("INVOKEVIRTUAL",STACK[1:-1],"is",f"({TAGKEY})Z"),("IRETURN",)])
    t = one(enum,"<init>")
    loc, string = "Lnet/minecraft/resources/ResourceLocation;", "Ljava/lang/String;"
    res = "Lnet/minecraft/resources/ResourceKey;"
    need(len(t)==13 and t[:7]==[("INSTANCE",),load(0),load(1),load(2),("INVOKESPECIAL","java/lang/Enum","<init>",f"({string}I)V"),
         load(0),("GETSTATIC","net/minecraft/core/registries/Registries","ITEM",res)] and t[7][0]=="STRING" and
         t[8:]==[load(3),("INVOKESTATIC",loc[1:-1],"fromNamespaceAndPath",f"({string}{string}){loc}"),
         ("INVOKESTATIC",TAGKEY[1:-1],"create",f"({res}{loc}){TAGKEY}"),("PUTFIELD",*gate[3][1:]),("RETURN",)])
    enums = one(enum,"<clinit>")
    write = ("PUTSTATIC", *gate[2][1:])
    need(enums.count(write)==1)
    idx = enums.index(write)
    args = enums[idx-6:idx]
    need(len(args)==6 and args[:3]==[("NEW",enum),("DUP",),("STRING",gate[2][2])] and
         args[3][0]=="INT" and args[4][0]=="STRING" and args[5]==("INVOKESPECIAL",enum,"<init>",f"({string}I{string})V"))
    tag = t[7][1] + ":" + args[4][1]
    need(re.fullmatch(r"[a-z0-9_.-]+:[a-z0-9_./-]+", tag))
    return dict(output=keys[0], tag=tag)



VALUE_BOX = BASE_SCROLL.rsplit("/scrollValue/", 1)[0] + "/ValueBoxTransform"
SIDED_BOX = VALUE_BOX + "$Sided"
CENTER_BOX = VALUE_BOX.rsplit("/", 1)[0] + "/CenteredSideValueBoxTransform"
BOX_BS = "net/minecraft/world/level/block/state/BlockState"
BOX_DIR = "net/minecraft/core/Direction"
BOX_AXIS = BOX_DIR + "$Axis"
BOX_VEC = "net/minecraft/world/phys/Vec3"
BOX_PREFIX = f"(Lnet/minecraft/world/level/LevelAccessor;Lnet/minecraft/core/BlockPos;L{BOX_BS};"
BOX_LOCAL = BOX_PREFIX + f")L{BOX_VEC};"
BOX_TEST = BOX_PREFIX + f"L{BOX_VEC};)Z"
BOX_SIDE = f"(L{BOX_BS};L{BOX_DIR};)Z"
BOX_LIST = "(Ljava/util/List;)V"
BOX_PRED = "Ljava/util/function/BiPredicate;"
BOX_GET = ("INVOKEVIRTUAL",BOX_BS,"getValue",
           "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/lang/Comparable;")
BOX_GET_AXIS = ("INVOKEVIRTUAL",BOX_DIR,"getAxis",f"()L{BOX_AXIS};")
BOX_CAST = ("CHECKCAST",BOX_DIR)
BOX_SCALE = ("INVOKEVIRTUAL",BOX_VEC,"scale",f"(D)L{BOX_VEC};")
BOX_ADD = ("INVOKEVIRTUAL",BOX_VEC,"add",f"(L{BOX_VEC};)L{BOX_VEC};")


def value_box_south(code):
    """Lower the centered south-face vector, not an arbitrary vector expression."""
    voxel = ("INVOKESTATIC","net/createmod/catnip/math/VecHelper","voxelSpace",f"(DDD)L{BOX_VEC};")
    if (len(code) != 6 or code[:3] != [("INSTANCE",),("DOUBLE","8.0"),("DOUBLE","8.0")]
            or code[3][0] != "DOUBLE" or code[4:] != [voxel,("ARETURN",)]):
        raise ValueError("review value-box center transform")
    z = float(code[3][1])
    if not (8 <= z <= 16):
        raise ValueError("review value-box center depth")
    return z - 8


def value_box_comparison(tail, start):
    """Return the boolean outcome of equality from a complete branch return."""
    if (len(tail) != 5 or tail[0][0] not in ("IF_ACMPEQ","IF_ACMPNE")
            or tail[0][1] != str(start+3) or tail[2] != ("GOTO",str(start+4))
            or tail[4] != ("IRETURN",)
            or {tail[1],tail[3]} != {("INT","0"),("INT","1")}):
        raise ValueError("review value-box comparison branches")
    return tail[3 if tail[0][0] == "IF_ACMPEQ" else 1] == ("INT","1")


def box_facing(op):
    return (op[:1] == ("GETSTATIC",) and op[2:] ==
            ("FACING","Lnet/minecraft/world/level/block/state/properties/DirectionProperty;"))


def box_local_delta(code):
    """Fold consecutive authored translations by the same facing normal."""
    if len(code) < 18 or not box_facing(code[2]) or code[:2] != [("INSTANCE",),("LOAD","3")]:
        raise ValueError("review value-box local offset")
    local = [BOX_GET,BOX_CAST,("STORE","4"),*[("LOAD",str(n)) for n in range(4)],
             ("INVOKESPECIAL",SIDED_BOX,"getLocalOffset",BOX_LOCAL)]
    if code[3:11] != local or code[-1] != ("ARETURN",):
        raise ValueError("review the value-box facing transform")
    normal = [("LOAD","4"),("INVOKEVIRTUAL",BOX_DIR,"getNormal","()Lnet/minecraft/core/Vec3i;"),
              ("INVOKESTATIC",BOX_VEC,"atLowerCornerOf",f"(Lnet/minecraft/core/Vec3i;)L{BOX_VEC};")]
    step = [("NEW",BOX_VEC),("DUP",),("LOAD","4"),
            ("INVOKEVIRTUAL",BOX_DIR,"step","()Lorg/joml/Vector3f;"),
            ("INVOKESPECIAL",BOX_VEC,"<init>","(Lorg/joml/Vector3f;)V")]
    body, delta = code[11:-1], 0.0
    for source in (normal,step):
        count = len(source)
        if body[:count] != source:
            if source is normal:
                raise ValueError("review the value-box normal")
            break
        if len(body) < count+3 or body[count][0] != "DOUBLE" or body[count+1:count+3] != [BOX_SCALE,BOX_ADD]:
            raise ValueError("review the value-box translation")
        amount = float(body[count][1])
        if not math.isfinite(amount) or abs(amount) > 0.5:
            raise ValueError("review the value-box translation magnitude")
        delta += 16 * amount
        body = body[count+3:]
    if body or abs(delta) > 8:
        raise ValueError("unrecognized value-box translation")
    return code[2], delta


def box_side_rule(code, field, centered):
    if centered:
        # Both schedules read the same BlockState property and the actual hit
        # face, but the switch polarity must come from the real return branch.
        state = [("LOAD","0"),field,BOX_GET]
        opposite = [("LOAD","1"),("INVOKEVIRTUAL",BOX_DIR,"getOpposite",f"()L{BOX_DIR};")]
        if code[:6] == [("STATIC",),*state,*opposite]:
            return "Opposite" if value_box_comparison(code[6:], 5) else "ExceptOpposite"
        if code[:8] == [("STATIC",),("LOAD","1"),BOX_GET_AXIS,*state,BOX_CAST,BOX_GET_AXIS]:
            return "SameAxis" if value_box_comparison(code[8:], 7) else "AcrossAxis"
    else:
        # The sided-motor family additionally hides the underside when mounted
        # sideways. Other face gates stay for review.
        prefix = [("INSTANCE",),("LOAD","1"),field,BOX_GET,BOX_CAST,("STORE","3"),
                  ("LOAD","3"),BOX_GET_AXIS,("GETSTATIC",BOX_AXIS,"Y",f"L{BOX_AXIS};"),
                  ("IF_ACMPEQ","14"),("LOAD","2"),("GETSTATIC",BOX_DIR,"DOWN",f"L{BOX_DIR};"),
                  ("IF_ACMPNE","14"),("INT","0"),("IRETURN",),
                  ("LOAD","2"),BOX_GET_AXIS,("LOAD","3"),BOX_GET_AXIS]
        if code[:19] == prefix and not value_box_comparison(code[19:], 18):
            return "MotorSides"
    raise ValueError("review value-box face predicates")


# These are shared library implementations, not the selected machine methods.
# A different transform/hit or angle implementation must be reviewed instead
# of silently expanding the native target geometry.
BOX_LIBRARY = {
    (VALUE_BOX,"<init>","()V"): "0fc0b44621a3823fd16a12443c56ed46d6693fb48db5a42e4d702d4a7d563e9a",
    (VALUE_BOX,"testHit",BOX_TEST): "a12af5f0ac535d46f73e8935c05057ec11e4628f3508e00803b1cd1062c89c1e",
    (SIDED_BOX,"<init>","()V"): "31dc70344bfbcdaf3a6863b96ae893ade7ba593c22c9da8e3d00121179d622d4",
    (SIDED_BOX,"getLocalOffset",BOX_LOCAL): "4b4fe4dbaaf0b539cb3fec6f857aff9f3162ba21fed751dddaa0b7c258e02dbb",
    (SIDED_BOX,"testHit",BOX_TEST): "b7c396cd16965e0cfaff6f8f979c24bfd0a7e699ec5b63dab1265bffeacec265",
    (CENTER_BOX,"<init>",f"({BOX_PRED})V"): "bfc450f5b282331ed3e0fc4422f5667eb01d7c8045bfecd2353180b143481318",
    (CENTER_BOX,"isSideActive",BOX_SIDE): "4d40f246e3449e44be3d0060e321858122e48afe83b6f01bce4065b6f26a0326",
}


def value_box_library(jar, release, spec):
    import zipfile
    from port_factory_receivers import ClassIndex

    owners = {cls for cls, _, _ in BOX_LIBRARY}
    paths = {owner + ".class" for owner in owners}
    if release.sha256 == spec["sha256"]:
        # The consuming selection already hashed the entire exact release.
        # Required class bytes are still individually verified on read.
        source, parent = jar, release
    else:
        source = sibling_release_path(jar, spec["jar"], spec["sha256"])
        parent = Release(source, normalize=False)
    if parent.sha256 != spec["sha256"] or not all(("class", path) in parent.hashes for path in paths):
        raise ValueError("missing or changed exact sided value-box library")
    if any(kind == "class" and name.startswith("META-INF/versions/") and name.split("/", 3)[-1] in paths
           for kind, name in parent.hashes):
        # Keep this existing library's stricter policy even without an active
        # Multi-Release manifest.
        raise ValueError("review version-specific value-box library")
    with zipfile.ZipFile(source) as archive:
        index = ClassIndex(archive, parent.hashes, {"--tables": "<type>"}, max_member=MAX_MEMBER)
        index.require(owners)
        methods = index.tables["--tables"]
    for method, wanted in BOX_LIBRARY.items():
        got = hashlib.sha256(json.dumps(methods.get(method),separators=(",",":")).encode()).hexdigest()
        if got != wanted:
            raise ValueError("review changed shared sided value-box library method")
    scale = methods.get((VALUE_BOX,"getScale","()F"))
    if (not scale or len(scale) != 3 or scale[:1] != [("INSTANCE",)]
            or scale[1][0] != "FLOAT" or scale[-1] != ("FRETURN",)):
        raise ValueError("review computed value-box radius")
    radius = float(scale[1][1])/2
    if not 0 < radius <= 0.5:
        raise ValueError("review value-box radius")
    return value_box_south(methods.get((CENTER_BOX,"getSouthLocation",f"()L{BOX_VEC};"),[])),radius


def value_box_target(methods, rule, library):
    owner, member, transform = (rule[k] for k in ("owner","field","transform"))
    code = methods.get((owner,"addBehaviours",BOX_LIST),[])
    field = [op[1:] for op in code if op[:3] == ("PUTFIELD",owner,member)]
    if len(field) != 1:
        raise ValueError(f"{owner}: expected one installed scroll field")
    get, put = (("GETFIELD",*field[0]),("PUTFIELD",*field[0]))
    end = code.index(put)
    added = [i for i in range(end+1,len(code)-2) if code[i:i+3] ==
             [get,("INVOKEINTERFACE","java/util/List","add","(Ljava/lang/Object;)Z"),("POP",)]]
    if (len(added) != 1 or code[added[0]-2:added[0]] != [("LOAD","1"),("LOAD","0")]
            or end == 0 or code[end-1][:1] != ("INVOKESPECIAL",)
            or code[end-1][2] != "<init>" or not code[end-1][3].startswith(
                f"(Lnet/minecraft/network/chat/Component;Lcom/simibubi/create/foundation/blockEntity/SmartBlockEntity;L{VALUE_BOX};")):
        raise ValueError(f"{owner}: cannot bind settings geometry to an installed scroll")
    if transform == CENTER_BOX:
        choices = [i for i in range(end-4) if code[i:i+2] == [("NEW",CENTER_BOX),("DUP",)]]
        if len(choices) != 1:
            raise ValueError(f"{owner}: expected one centered transform constructor")
        i, = choices
        callback, init, store = code[i+2:i+5]
        if (callback[:5] != ("LAMBDA","test",f"(){BOX_PRED}","STATIC",owner) or callback[6:] != (BOX_SIDE,)
                or init != ("INVOKESPECIAL",CENTER_BOX,"<init>",f"({BOX_PRED})V")
                or store[0] != "STORE" or code[i+5:end-1].count(store) != 0
                or code[end-2] != ("LOAD",store[1])):
            raise ValueError(f"{owner}: expected the centered value-box predicate on this scroll")
        predicate = methods.get((owner,callback[5],BOX_SIDE),[])
        fields = [op for op in predicate if box_facing(op)]
        if len(fields) != 1:
            raise ValueError(f"{owner}: unknown centered value-box facing")
        return dict(faces=box_side_rule(predicate,fields[0],True),radial=library[0],delta=0.0,radius=library[1])
    if ((transform,"<type>",SIDED_BOX) not in methods
            or any(key[1] in ("getScale","testHit") for key, _ in owner_method_items(methods, transform))
            or methods.get((transform,"<init>","()V")) != [("INSTANCE",),("LOAD","0"),
                ("INVOKESPECIAL",SIDED_BOX,"<init>","()V"),("RETURN",)]):
        raise ValueError(f"{transform}: review inheritance or value-box overrides")
    literal = [("NEW",transform),("DUP",),("INVOKESPECIAL",transform,"<init>","()V")]
    anchor = end-2-int(code[end-2][0] == "INT")
    if code[anchor-2:anchor+1] != literal:
        raise ValueError(f"{owner}: cannot bind the sided transform to the installed scroll")
    field,delta = box_local_delta(methods.get((transform,"getLocalOffset",BOX_LOCAL),[]))
    south = value_box_south(methods.get((transform,"getSouthLocation",f"()L{BOX_VEC};"),[]))
    faces = box_side_rule(methods.get((transform,"isSideActive",BOX_SIDE),[]),field,False)
    return dict(faces=faces,radial=south,delta=delta,radius=library[1])

def fixed_saved_bank_rules(policy, widths, banks):
    """Bind only existing proved key/wire/width pairs, not new source fields."""
    if "fixed_saved_banks" not in policy:
        return {}
    names = policy["fixed_saved_banks"]
    if (not isinstance(names, list) or not 1 <= len(names) <= 24
            or any(not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                   or name not in banks for name in names)
            or len(set(names)) != len(names)):
        raise ValueError("expected unique fixed bindings of prior saved banks")
    kinds = {"item_handler", "fixed_empty_list", "forwarded_container"}
    if any(banks[name] not in widths or widths[banks[name]].get("kind") not in kinds for name in names):
        raise ValueError("fixed saved bank requires a proved physical constructor field")
    return {name: banks[name] for name in sorted(names)}


def fixed_saved_bank_lines(bindings):
    if not bindings:
        return []
    lines = ["", "use moddedmc_processing_results::banks::FixedSavedItemBank;"]
    for name, width in sorted(bindings.items()):
        lines.extend((f"pub(crate) const {name}_FIXED: FixedSavedItemBank<{width}> =",
                      f"    {name}.fixed();"))
    return lines


def saved_bank_line(name, bank):
    declaration = f"pub(crate) const {name}: SavedItemBank ="
    value = f'SavedItemBank::{bank["layout"]}("{bank["key"]}");'
    return declaration + (" " if len(declaration)+len(value)<100 else "\n    ") + value


def render_locked_fixed_saved_banks(raw, before, after):
    """Append native width bindings solely from an immutable prior layout output."""
    if (not isinstance(before, dict) or not isinstance(after, dict) or "fixed_saved_banks" in before
            or {key: value for key, value in after.items() if key != "fixed_saved_banks"} != before):
        raise ValueError("retained fixed saved banks may only add the binding selection")
    widths = width_rules(before.get("constructor_widths", {}))
    banks = before.get("saved_banks", {})
    if (not isinstance(banks, dict)
            or any(not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                   or not isinstance(width, str) or width not in widths for name, width in banks.items())
            or len(set(banks.values())) != len(banks)):
        raise ValueError("invalid retained saved bank policy")
    fixed = fixed_saved_bank_rules(after, widths, banks)
    if not fixed:
        raise ValueError("retained rendering requires a new fixed saved bank selection")
    text = raw.decode("utf-8")
    if (not text.startswith("// Generated by scripts/port_layouts.py from reviewed release screens.\n")
            or not text.endswith("\n") or "\r" in text
            or "FixedSavedItemBank" in text or any(name + "_FIXED" in text for name in fixed)):
        raise ValueError("retained layout output must be the prior unbound generated Rust")
    for name, width in fixed.items():
        layout = {"item_handler": "handler", "fixed_empty_list": "vanilla_slots",
                  "forwarded_container": "ordered"}[widths[width]["kind"]]
        bank = re.findall(rf'^pub\(crate\) const {name}: SavedItemBank =\s+'
                          rf'SavedItemBank::{layout}\("([A-Za-z][A-Za-z0-9_]{{0,63}})"\);$',
                          text, re.MULTILINE)
        count = re.findall(rf"^pub\(crate\) const {width}: usize = ([1-9][0-9]{{0,2}});$", text,
                           re.MULTILINE)
        if (len(bank) != 1 or len(count) != 1 or not 1 <= int(count[0]) <= 127
                or layout == "vanilla_slots" and bank[0] != "Items"
                or text.count(f"const {name}: ") != 1 or text.count(f"const {width}: ") != 1
                or text.count(saved_bank_line(name, {"layout": layout, "key": bank[0]}) + "\n") != 1):
            raise ValueError(f"{name}: retained physical width or wire declaration differs")
    return raw + ("\n".join(fixed_saved_bank_lines(fixed)) + "\n").encode()


def native_screen_slot_rules(policy, devices):
    """Bind only existing physical device geometry to explicit native role adapters."""
    if "native_screen_slots" not in policy:
        return {}
    bindings = policy["native_screen_slots"]
    if (not isinstance(bindings, dict) or not 1 <= len(bindings) <= 32
            or any(not isinstance(name, str) or name not in devices
                   or not isinstance(mode, str)
                   or mode not in {"fixed_storage", "fixed_caller_role", "paged_storage"}
                   or (mode == "paged_storage") != ("page_data" in devices[name])
                   for name, mode in bindings.items())):
        raise ValueError("expected native screen bindings of proved fixed or paged device slots")
    return dict(sorted(bindings.items()))


def native_screen_device(rule, device):
    """Recheck the visible physical subset and the unchanged player inventory grid."""
    if not isinstance(device, dict):
        raise ValueError("expected retained native screen geometry")

    def coord(value):
        return type(value) is int and 0 <= value < 512

    def player_cells(origin):
        if (not isinstance(origin, list) or len(origin) != 3
                or not all(coord(v) for v in origin)):
            raise ValueError("invalid retained player inventory origin")
        x, y, hotbar = origin
        return [(x + 18 * (i % 9), y + 18 * (i // 9)) for i in range(27)] + [
            (x + 18 * i, hotbar) for i in range(9)]

    def geometry(cells):
        if any(not coord(x) or not coord(y) or any(
                abs(x - a) < 16 and abs(y - b) < 16 for a, b in cells[:i])
                for i, (x, y) in enumerate(cells)):
            raise ValueError("overlapping or out-of-bounds native screen geometry")

    if "page_data" in rule:
        if (device.keys() != {"grid", "inventory"} or not isinstance(device["grid"], list)
                or len(device["grid"]) != 4 or not all(coord(v) for v in device["grid"])
                or not isinstance(device["inventory"], list) or len(device["inventory"]) != 6):
            raise ValueError("invalid retained six-row native screen grid")
        x, y, dx, dy = device["grid"]
        if dx < 16 or dy < 16:
            raise ValueError("invalid retained native screen grid stride")
        for rows, origin in enumerate(device["inventory"], 1):
            geometry([(x + dx * (i % 9), y + dy * (i // 9)) for i in range(rows * 9)]
                     + player_cells(origin))
    else:
        cells = device.get("slots")
        allowed = {i for _, offset, count in rule["banks"] if offset is not None
                   for i in range(offset, offset + count)}
        if (device.keys() != {"slots", "inventory"} or not isinstance(cells, list)
                or not 1 <= len(cells) <= len(allowed)
                or any(not isinstance(row, list) or len(row) != 3 or type(row[0]) is not int
                       or row[0] not in allowed or not all(coord(v) for v in row[1:])
                       for row in cells)
                or [row[0] for row in cells] != sorted({row[0] for row in cells})):
            raise ValueError("invalid retained visible native screen bank indices")
        geometry([(x, y) for _, x, y in cells] + player_cells(device["inventory"]))


def device_slot_lines(name, device):
    """Keep the original compiled layout declarations byte-identical."""
    if "grid" in device:
        x, y, dx, dy = device["grid"]
        lines = [f"pub(crate) const {name}_PLAYER: [[u16; 3]; 6] = ["]
        lines.extend(f"    {v}," for v in device["inventory"])
        lines.append("];")
        lines.extend([f"pub(crate) fn {name.lower()}_slot(i: u8) -> (u16, u16) {{",
                      f"    ({x} + u16::from(i % 9) * {dx}, {y} + u16::from(i / 9) * {dy})", "}"])
        return lines
    rows = device["slots"]
    lines = [f"pub(crate) const {name}_PLAYER: [u16; 3] = {device['inventory']};",
             f"pub(crate) const {name}_SLOTS: [(u8, u16, u16); {len(rows)}] = ["]
    lines.extend(f"    ({i}, {x}, {y})," for i, x, y in rows)
    lines.append("];")
    return lines


def retained_screen_device(text, name, rule):
    """Recover the exact old canonical device declaration, not a new layout."""
    lines = text.splitlines()
    prefix = f"pub(crate) const {name}_PLAYER: "
    starts = [i for i, line in enumerate(lines) if line.startswith(prefix)]
    try:
        if len(starts) != 1:
            raise ValueError("ambiguous player declaration")
        start = starts[0]
        if "page_data" in rule:
            if (lines[start] != prefix + "[[u16; 3]; 6] = ["
                    or text.count(f"fn {name.lower()}_slot(") != 1):
                raise ValueError("ambiguous page declaration")
            player = [json.loads(line.strip()[:-1]) for line in lines[start + 1:start + 7]]
            match = re.fullmatch(
                r"    \(([0-9]{1,3}) \+ u16::from\(i % 9\) \* ([0-9]{1,3}), "
                r"([0-9]{1,3}) \+ u16::from\(i / 9\) \* ([0-9]{1,3})\)",
                lines[start + 9])
            if match is None:
                raise ValueError("missing prior grid")
            x, dx, y, dy = map(int, match.groups())
            device = {"grid": [x, y, dx, dy], "inventory": player}
        else:
            head = prefix + "[u16; 3] = "
            if (not lines[start].startswith(head) or not lines[start].endswith(";")
                    or text.count(f"const {name}_SLOTS: ") != 1):
                raise ValueError("ambiguous fixed declaration")
            player = json.loads(lines[start][len(head):-1])
            count = re.fullmatch(rf"pub\(crate\) const {name}_SLOTS: \[\(u8, u16, u16\); ([1-9][0-9]?)\] = \[",
                                 lines[start + 1])
            if count is None or not 1 <= int(count[1]) <= 54:
                raise ValueError("missing prior visible rows")
            slots = []
            for line in lines[start + 2:start + 2 + int(count[1])]:
                row = re.fullmatch(r"    \(([0-9]{1,3}), ([0-9]{1,3}), ([0-9]{1,3})\),", line)
                if row is None:
                    raise ValueError("malformed prior visible row")
                slots.append(list(map(int, row.groups())))
            device = {"slots": slots, "inventory": player}
        native_screen_device(rule, device)
        expected = device_slot_lines(name, device)
        if lines[start:start + len(expected)] != expected:
            raise ValueError("device declaration is not the prior canonical emitter output")
    except (ValueError, IndexError, TypeError) as error:
        raise ValueError(f"{name}: invalid retained native screen declaration: {error}") from error
    return device


def native_screen_slot_lines(bindings, devices):
    if not bindings:
        return []
    lines = ["", "use moddedmc_api::native_screen::{Role, Slot};"]
    if "fixed_storage" in bindings.values():
        lines.extend(("", "const fn native_screen_storage_row(row: (u8, u16, u16)) -> Slot {",
                      "    Slot {", "        index: row.0,", "        role: Role::Storage,",
                      "        x: row.1,", "        y: row.2,", "    }", "}"))
    for name, mode in sorted(bindings.items()):
        lines.append("")
        if mode == "fixed_storage":
            lines.append(f"pub(crate) const {name}_NATIVE_SLOTS: [Slot; {name}_SLOTS.len()] = [")
            lines.extend(f"    native_screen_storage_row({name}_SLOTS[{i}]),"
                         for i in range(len(devices[name]["slots"])))
            lines.append("];")
        elif mode == "fixed_caller_role":
            lines.extend((
                f"pub(crate) fn {name.lower()}_native_slots(role: impl Fn(u8) -> Role) -> [Slot; {name}_SLOTS.len()] {{",
                f"    {name}_SLOTS.map(|(index, x, y)| Slot {{",
                "        index,", "        role: role(index),", "        x,", "        y,", "    })", "}",
            ))
        else:
            lines.extend((
                f"pub(crate) fn {name.lower()}_native_slots(count: usize) -> Option<([u16; 3], Vec<Slot>)> {{",
                "    let rows = count.div_ceil(9);",
                f"    let &inventory = {name}_PLAYER.get(rows.checked_sub(1)?)?;",
                "    let slots = (0..count as u8)", "        .map(|index| {",
                f"            let (x, y) = {name.lower()}_slot(index);",
                "            Slot {", "                index,", "                role: Role::Storage,",
                "                x,", "                y,", "            }", "        })", "        .collect();",
                "    Some((inventory, slots))", "}",
            ))
    return lines


def render_locked_native_screen_slots(raw, before, after):
    """Append reviewed native adapters from the exact prior retained layout output."""
    key = "native_screen_slots"
    if (not isinstance(before, dict) or not isinstance(after, dict) or key in before or key not in after
            or json.dumps(before, sort_keys=True) != json.dumps(
                {k: v for k, v in after.items() if k != key}, sort_keys=True)):
        raise ValueError("retained native screen slots may only add adapter selection")
    rules = port_menu_slots.physical_rules(before.get("device_slots", {}))
    bindings = native_screen_slot_rules(after, rules)
    text = raw.decode("utf-8")
    if (not text.startswith("// Generated by scripts/port_layouts.py from reviewed release screens.\n")
            or not text.endswith("\n") or "\r" in text or "native_screen::{Role, Slot}" in text
            or "native_screen_storage_row" in text
            or any(name + "_NATIVE_SLOTS" in text or name.lower() + "_native_slots(" in text
                   for name in bindings)):
        raise ValueError("retained native screen output must be the prior unbound Rust declaration")
    devices = {name: retained_screen_device(text, name, rules[name]) for name in bindings}
    return raw + ("\n".join(native_screen_slot_lines(bindings, devices)) + "\n").encode()


def select(jar, policy, expected=None):
    with reuse_registration_process():
        return _select_inner(jar, policy, expected=expected)


def _select_inner(jar, policy, expected=None):
    if not isinstance(policy, dict) or policy.keys() - {"grid", "screens", "sprites", "watch", "menus", "handlers", "constructor_widths", "inventory_limits", "scroll_boards", "device_slots", "machine_ports", "saved_banks", "fixed_saved_banks", "native_screen_slots", "value_box_targets", "value_box_library"}:
        raise ValueError("expected a grid, sprites, fixed screens or inventory handlers")
    fixed, watch = policy.get("screens", {}), policy.get("watch", [])
    if (not isinstance(fixed, dict) or not isinstance(watch, list)
            or any(not isinstance(group, list) or not group for group in fixed.values())):
        raise ValueError("expected screen groups and a list of watched classes")
    owners = [cls for group in fixed.values() for cls in group]
    devices = port_menu_slots.physical_rules(policy.get("device_slots", {}))
    native_screens = native_screen_slot_rules(policy, devices)
    for rule in devices.values():
        owners.extend([rule["entry"][0], *rule["classes"]])
    menus = port_menu_slots.rules(policy.get("menus", {}))
    for rule in menus.values():
        owners.extend((rule["menu"], rule["screen"]))
        if "ghost" in rule:
            owners.append(rule["inventory"])
        if "widget" in rule:
            owners.append(rule["widget"])
    nested = tuple(rule["menu"] + "$" for rule in menus.values())
    textures = {}
    boards = policy.get("scroll_boards", {})
    if not isinstance(boards, dict):
        raise ValueError("expected named scroll provider rules")
    for rule in boards.values():
        if (not isinstance(rule, dict) or rule.keys() != {"owner","field","behaviour","limit","title"}
                or not all(isinstance(rule[k],str) and rule[k] for k in ("owner","field","behaviour","title"))
                or not re.fullmatch(r"[a-zA-Z_$][\w$]*",rule["field"])
                or not (type(rule["limit"]) is int or rule["limit"]=="owner" or
                        isinstance(rule["limit"],list) and len(rule["limit"])==2 and
                        all(isinstance(v,str) and v for v in rule["limit"]))):
            raise ValueError("expected a named scroll field, behaviour and source limit")
        owners.append(rule["owner"])
        if rule["behaviour"] not in (BASE_SCROLL, KINETIC_SCROLL):
            owners.append(rule["behaviour"])
    hit_boxes = policy.get("value_box_targets", {})
    library = policy.get("value_box_library")
    if (not isinstance(hit_boxes,dict) or bool(hit_boxes) != (library is not None)
            or library is not None and (not isinstance(library,dict) or set(library) != {"jar","sha256"}
                or not isinstance(library["jar"],str) or not re.fullmatch(r"[a-zA-Z0-9.+_-]{1,110}\.jar",library["jar"])
                or not isinstance(library["sha256"],str) or not re.fullmatch(r"[a-f0-9]{64}",library["sha256"]))):
        raise ValueError("expected value-box targets and one pinned sibling library")
    for row in hit_boxes.values():
        if (not isinstance(row,dict) or row.keys() != {"owner","field","transform"}
                or not all(isinstance(v,str) for v in row.values()) or not re.fullmatch(r"[a-zA-Z_$][\w$]*",row["field"])):
            raise ValueError("expected a value-box target owner, field and transform")
        owners.append(row["owner"])
        if row["transform"] != CENTER_BOX:
            owners.append(row["transform"])
    names = list(fixed) + list(boards) + [name + suffix for name in devices for suffix in ("_SLOTS", "_PLAYER")]
    names.extend(name + "_NATIVE_SLOTS" for name, mode in native_screens.items() if mode == "fixed_storage")
    names.extend(hit_boxes)
    widths = width_rules(policy.get("constructor_widths", {}))
    names.extend(widths)
    owners.extend(cls for rule in widths.values() for cls in width_sources(rule))
    limits = inventory_limit_rules(policy.get("inventory_limits", {}))
    names.extend(limits)
    owners.extend(cls for rule in limits.values() for cls in inventory_limit_sources(rule))
    paired_kinds = {"smart_inventory_pair", "resource_array_pair", "logical_empty_list", "anonymous_item_handler"}
    persisted_banks = policy.get("saved_banks", {})
    if (not isinstance(persisted_banks, dict)
            or any(not isinstance(k, str) or k not in widths or widths[k].get("kind") in paired_kinds
                   for k in persisted_banks.values())
            or len(set(persisted_banks.values())) != len(persisted_banks)):
        raise ValueError("expected saved banks bound to distinct proved constructor fields")
    names.extend(persisted_banks)
    fixed_banks = fixed_saved_bank_rules(policy, widths, persisted_banks)
    names.extend(name + "_FIXED" for name in fixed_banks)
    machines = policy.get("machine_ports", {})
    if not isinstance(machines, dict):
        raise ValueError("expected named machine ports")
    for name, rule in machines.items():
        if isinstance(rule, dict) and rule.keys() == {"worldly"}:
            row = rule["worldly"]
            if (not isinstance(row, dict) or row.keys() != {"owner", "registration", "facing", "bank", "recipe"}
                    or any(not isinstance(row[k], str) or not row[k] for k in ("owner", "bank", "recipe"))
                    or any(not isinstance(row[k], list) or len(row[k]) != 2
                           or not all(isinstance(v, str) and v for v in row[k]) for k in ("registration", "facing"))
                    or row["bank"] not in widths or widths[row["bank"]].get("kind") in paired_kinds
                    or widths[row["bank"]].get("field", [None])[0] != row["owner"]):
                raise ValueError("expected a declared WorldlyContainer with a constructor bank and facing source")
            owners.append(row["owner"])
            names.extend([name + "_PORT", name + "_OUTPUT"])
            continue
        if not isinstance(rule, dict) or set(rule) not in (
                {"registration","wrapper","banks","recipe"}, {"registration","wrapper","banks","item_tag_enum"}):
            raise ValueError("expected a recipe bank or tagged machine port")
        reg, banks = rule["registration"], rule["banks"]
        if (not isinstance(reg,list) or len(reg)!=3 or not all(isinstance(v,str) and v for v in reg) or
                not isinstance(rule["wrapper"],str) or not isinstance(banks,list) or
                len(banks)!=(2 if "recipe" in rule else 1) or
                any(not isinstance(k,str) or k not in widths or widths[k].get("kind") in paired_kinds for k in banks) or len(set(banks))!=len(banks)):
            raise ValueError("expected registered machine handler with anchored physical banks")
        names.append(name + "_OUTPUT")
        owners.extend([reg[0], rule["wrapper"]])
        if "item_tag_enum" in rule:
            names.append(name + "_ITEM_TAG")
            owners.append(rule["item_tag_enum"])
    handlers = policy.get("handlers", {})
    if not isinstance(handlers, dict):
        raise ValueError("expected named inventory handlers")
    for name, rule in handlers.items():
        if (not isinstance(rule, dict) or rule.keys() != {"owner", "parent"}
                or not isinstance(rule["parent"], str) or not re.fullmatch(r"[\w$]+(?:/[\w$]+)*", rule["parent"])):
            raise ValueError("expected inventory handler owner and parent")
        owners.append(rule["owner"])
        names.extend((name + "_SLOTS", name + "_LIMIT"))
    atlas = None
    atlas_name = None
    if "sprites" in policy:
        rule = policy["sprites"]
        atlas_name = sprite_atlas(rule)
        owners.append(rule["owner"])
        names.extend(["ICON_ATLAS", *("ICON_" + n for n in rule["regions"])])
    if "grid" in policy:
        rule = policy["grid"]
        if (not isinstance(rule, dict) or rule.keys() != {"owner", "columns", "rows", "variants"}
                or not isinstance(rule["variants"], list) or not rule["variants"]
                or not all(isinstance(rule[key], str) for key in ("columns", "rows"))):
            raise ValueError("expected grid owner, columns and rows getters, and ordered variants")
        owners.append(rule["owner"])
        names.extend(rule["variants"])
    if ((not names and not menus) or any(not isinstance(n, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]*", n) for n in names)
            or len(names) != len(set(names)) or len(names) > 256):
        raise ValueError("expected unique upper-case size names")
    if any(not isinstance(cls, str) or not re.fullmatch(r"[\w$]+(?:/[\w$]+)*", cls) for cls in owners + watch):
        raise ValueError("expected internal class names")
    selected = {cls + ".class" for cls in owners}
    watched = {cls + ".class" for cls in watch}
    watched.update(rule["owner"] + ".class" for rule in handlers.values())
    watched.update(cls + ".class" for rule in limits.values() for cls in inventory_limit_sources(rule))
    watched.update(rule[role] + ".class" for rule in menus.values()
                   for role in ("menu", "screen", "inventory", "ghost", "widget") if role in rule)
    reg = Registrations()
    reg.markers = (b"",)
    # Selected anonymous widths and actual inventory-limit owners need
    # non-final declarations and complete write/constant-pool setter evidence.
    # Keep the ordinary and device-slot dialects unchanged for old witnesses.
    field_classes = {cls + ".class" for rule in widths.values()
                     if rule.get("kind") == "anonymous_item_handler" for cls in width_sources(rule)}
    field_classes.update(rule["field"][0] + ".class" for rule in limits.values())
    field_reg = Registrations()
    field_reg.markers = (b"",)

    def visit(kind, name, raw):
        nonlocal atlas
        if kind == "assets" and name == atlas_name:
            atlas = png_size(name, raw)
        if (menus and kind == "assets" and name.endswith(".png") and len(raw) >= 24
                and raw.startswith(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")):
            textures[name] = png_size(name, raw)
        if kind != "class":
            return
        if name.startswith("META-INF/versions/"):
            target = name.split("/", 3)[-1]
            if target in selected | watched or target.startswith(nested):
                raise ValueError(f"{name}: review version-specific screen")
        if name in selected or name.startswith(nested):
            if name.startswith(nested):
                watched.add(name)
            reg(kind, name, raw)
        if name in field_classes:
            field_reg(kind, name, raw)

    release = Release(jar, visit, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during layout analysis")
    # API classes whose size contract is used must remain external to the
    # selected release. A bundled same-name or multi-release class can
    # change the apparent allocation semantics.
    width_kinds = {rule.get("kind") for rule in widths.values()}
    external = set()
    if "logical_empty_list" in width_kinds:
        external.update((MC_LIST, MC_ITEM, MC_RANDOM_CONTAINER))
    if width_kinds & {"smart_inventory_pair", "anonymous_item_handler"}:
        external.update((HANDLER, HANDLER_IFACE))
    if "resource_array_pair" in width_kinds:
        external.add(MC_ITEM)
    if any(rule["kind"] == "handler" for rule in limits.values()):
        external.update((HANDLER, HANDLER_IFACE, HANDLER_VIEW, "java/lang/Object"))
    if any(rule["kind"] == "container" for rule in limits.values()):
        external.update((MC_ITEM, MC_SIMPLE_CONTAINER, "net/minecraft/world/level/block/entity/BlockEntity",
                         "net/minecraft/world/level/Level", "java/util/function/Supplier"))
    if external:
        for kind, path in release.hashes:
            if kind == "class" and path.endswith(".class"):
                logical = path.split("/", 3)[-1] if path.startswith("META-INF/versions/") else path
                if logical[:-6] in external:
                    raise ValueError(f"{path}: shadows a selected inventory dependency")
    for path in sorted(selected | watched):
        if ("class", path) not in release.hashes:
            raise ValueError(f"missing layout class {path}")
    int_arrays = bool(devices) or any("worldly" in rule for rule in machines.values())
    typed = next(method_groups([reg], "--device-slots" if int_arrays else "--tables"))
    # Legacy method witnesses retain their original opcode spelling. One JVM scan
    # suffices even when an existing width pass and a device share their classes.
    methods = ({key: [("NEWARRAY",) if op == ("INT_ARRAY",) else op for op in body]
                for key,body in typed.items()} if int_arrays else typed)
    if field_classes:
        declarations = next(method_groups([field_reg], "--settings"))
        methods = dict(methods)
        for path in field_classes:
            owner = path[:-6]
            for name in ("<fields>", "<writes>"):
                key = (owner, name, "-")
                if key not in declarations:
                    raise ValueError(f"{owner}: missing anonymous inventory field authority")
                methods[key] = declarations[key]
    sizes = grids(methods, policy["grid"]) if "grid" in policy else {}
    for name, group in fixed.items():
        dims = [screen(methods, owner) for owner in group]
        if any(pair != dims[0] for pair in dims):
            raise ValueError(f"{name}: review screens that no longer share their size")
        sizes[name] = dims[0]
    hashes = {path: release.hashes["class", path] for path in sorted(watched)}
    if atlas_name:
        sizes.update(sprites(methods, policy["sprites"], atlas))
        sizes["ICON_ATLAS"] = list(atlas)
        hashes[atlas_name] = release.hashes["assets", atlas_name]
    result = dict(sizes=sizes, watched=hashes)
    if machines:
        result["machine_ports"] = {
            name: machine_output(typed if "worldly" in rule else methods, rule, widths)
            for name, rule in sorted(machines.items())
        }
    if persisted_banks:
        result["saved_banks"] = {
            name: saved_bank(methods, widths[key]) for name, key in sorted(persisted_banks.items())
        }
    if fixed_banks:
        result["fixed_saved_banks"] = fixed_banks
    if devices:
        result["device_slots"] = {name: port_menu_slots.physical_layout(typed, rule)
                                  for name,rule in sorted(devices.items())}
    if native_screens:
        for name in native_screens:
            native_screen_device(devices[name], result["device_slots"][name])
        result["native_screen_slots"] = native_screens
    if boards:
        result["scroll_boards"] = {name: scroll_spec(methods, rule) for name,rule in sorted(boards.items())}
    if hit_boxes:
        inherited = value_box_library(jar,release,library)
        result["value_box_targets"] = {name: value_box_target(methods,rule,inherited)
                                       for name,rule in sorted(hit_boxes.items())}
    if widths:
        result["constructor_widths"] = {
            key: constructor_width(methods, rule) for key, rule in sorted(widths.items())
        }
    if limits:
        result["inventory_limits"] = {
            key: inventory_limit(methods, rule) for key, rule in sorted(limits.items())
        }
    if handlers:
        result["handlers"] = {key: fixed_handler(methods, **rule) for key, rule in sorted(handlers.items())}
    if menus:
        result["menus"] = {key: port_menu_slots.layout(methods, key, rule, screen(methods, rule["screen"]), textures)
                           for key, rule in sorted(menus.items())}
        for key, panel in result["menus"].items():
            path = texture(key.partition(":")[0], panel["texture"])
            hashes[path] = release.hashes["assets", path]
    return result


def check_update(old, new):
    if old.get("value_box_targets") != new.get("value_box_targets"):
        raise ValueError("review changed active faces or value-box geometry")
    if old.get("scroll_boards") != new.get("scroll_boards"):
        raise ValueError("review changed range, default, wrench or clipboard behaviour")
    if old.get("constructor_widths") != new.get("constructor_widths"):
        raise ValueError("review changed constructor width before migrating inventories")
    if old.get("machine_ports") != new.get("machine_ports"):
        raise ValueError("review changed machine sidedness, bank or item admission")
    fixed_banks = old.get("fixed_saved_banks", {})
    if fixed_banks != new.get("fixed_saved_banks", {}):
        raise ValueError("review changed fixed saved inventory bindings")
    if any(old.get("saved_banks", {}).get(name) != new.get("saved_banks", {}).get(name)
           for name in fixed_banks):
        raise ValueError("review changed selected saved inventory keys or wire layouts")
    if old.get("handlers") != new.get("handlers"):
        raise ValueError("review changed inventory capacity or slot limit")
    if old.get("inventory_limits") != new.get("inventory_limits"):
        raise ValueError("review changed fixed physical inventory limits")
    if old.get("device_slots") != new.get("device_slots"):
        raise ValueError("review changed physical device slots and player inventory")
    if old.get("native_screen_slots") != new.get("native_screen_slots"):
        raise ValueError("review changed native screen slot bindings")
    if old.get("menus") != new.get("menus"):
        raise ValueError("review changed release menu slots")
    for field in ("sizes", "watched"):
        for key in sorted(old[field].keys() | new[field].keys()):
            if old[field].get(key) != new[field].get(key):
                raise ValueError(f"{key}: review layout coordinates and client checks before refreshing")


def module(chosen):
    lines = ["// Generated by scripts/port_layouts.py from reviewed release screens."]
    if chosen.get("scroll_boards"):
        lines.append("use moddedmc_api::services::create_value_settings::ScrollBoard;")
    if chosen.get("value_box_targets"):
        lines.append("use moddedmc_api::services::create_value_settings::{ValueBoxFaces, ValueBoxTarget};")
    machine_ports = chosen.get("machine_ports", {})
    worldly = any("worldly" in row for row in machine_ports.values())
    bank_import = "use moddedmc_processing_results::banks::SavedItemBank;"
    if chosen.get("saved_banks") and worldly:
        lines.append(bank_import)
    if machine_ports:
        lines.append("use moddedmc_processing_results::{MachineOutput, WorldlyMachinePort};"
                     if worldly else "use moddedmc_processing_results::MachineOutput;")
    if chosen.get("saved_banks") and not worldly:
        lines.append(bank_import)
    for name,row in sorted(chosen.get("value_box_targets", {}).items()):
        args = ", ".join([f'ValueBoxFaces::{row["faces"]}',
                          *(str(row[key]) for key in ("radial","delta","radius"))])
        lines.extend([f"pub(crate) const {name}: ValueBoxTarget =",
                      f"    ValueBoxTarget::new({args});"])
    for name, row in sorted(chosen.get("scroll_boards", {}).items()):
        args = (json.dumps(row["key"]),str(row["default"]),str(row["wrench"]).lower(),
                str(row["signed"]).lower(),"None" if row["board"] is None else f'Some({row["board"]})')
        init = "ScrollBoard::new(" + ", ".join(args) + ");"
        decl = f"pub(crate) const {name}: ScrollBoard ="
        lines.append(decl + (" " if len(decl)+len(init)<100 else "\n    ") + init)
    for name, dims in sorted(chosen["sizes"].items()):
        lines.append(f"pub(crate) const {name}: [u16; {len(dims)}] = {dims};")
    for name, device in sorted(chosen.get("device_slots", {}).items()):
        lines.extend(device_slot_lines(name, device))
    for name, handler in sorted(chosen.get("handlers", {}).items()):
        lines.append(f"pub(crate) const {name}_SLOTS: usize = {handler['slots']};")
        lines.append(f"pub(crate) const {name}_LIMIT: u8 = {handler['limit']};")
    for name, row in sorted(machine_ports.items()):
        if worldly := row.get("worldly"):
            args = [f"&{worldly[k]}" for k in ("bottom", "clockwise", "counterclockwise", "ordinary")]
            args.append(str(worldly["recipe_slot"]))
            lines.extend([f"pub(crate) const {name}_PORT: WorldlyMachinePort =",
                          f"    WorldlyMachinePort::new({', '.join(args)});"])
        start = row.get("skip", "0")
        end = (start + " + " if "skip" in row else "") + row["output"]
        name_line = f"pub(crate) const {name}_OUTPUT: MachineOutput ="
        rhs = f"MachineOutput({start}..{end});"
        lines.append(name_line + (" " if len(name_line)+len(rhs)<100 else "\n    ") + rhs)
        if "tag" in row:
            lines.append(f'pub(crate) const {name}_ITEM_TAG: &str = "{row["tag"]}";')
    for name, bank in sorted(chosen.get("saved_banks", {}).items()):
        lines.append(saved_bank_line(name, bank))
    for name, width in sorted(chosen.get("constructor_widths", {}).items()):
        lines.append(f"pub(crate) const {name}: usize = {width};")
    for name, limit in sorted(chosen.get("inventory_limits", {}).items()):
        lines.append(f"pub(crate) const {name}: u8 = {limit};")
    lines.extend(fixed_saved_bank_lines(chosen.get("fixed_saved_banks", {})))
    lines.extend(native_screen_slot_lines(chosen.get("native_screen_slots", {}), chosen.get("device_slots", {})))
    return ("\n".join(lines) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="create a new reviewed module")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--emit-menus", action="store_true", help="print native screen geometry for reviewed menu classes")
    args = parser.parse_args()
    try:
        rules = safe_path(args.port / "layouts-rules.json")
        chosen = select(args.jar, decode(rules.read_bytes(), rules)[0])
        if args.emit_menus:
            if not chosen.get("menus"):
                parser.error("add menus to layouts-rules.json")
            print(json.dumps(chosen["menus"], sort_keys=True, indent=2))
            return 0
        port_menu_slots.check(args.port, chosen.get("menus", {}))
        changes = changed_files({args.port / OUTPUT: module(chosen)}, {}, args.write)
        if args.write:
            write_files(changes)
        print(json.dumps(dict(chosen, changed=bool(changes)), sort_keys=True))
        return int(args.check and bool(changes))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
