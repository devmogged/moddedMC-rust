"""Reviewed inventory bounds from exact constructor and consumer source proofs."""

import hashlib
import json
import re

from port_classfile import method_parameters, owner_method_items, parameter_slots, straight_line


def fixed_handler(methods, owner, parent):
    """Only a direct super(int) capacity and an unconditional per-slot limit."""
    handlers = {key[1:]: code for key, code in owner_method_items(methods, owner)}
    constructors = [desc for name, desc in handlers if name == "<init>"]
    init = handlers.get(("<init>", "()V"), ())
    limit = handlers.get(("getSlotLimit", "(I)I"), ())
    if (("<type>", parent) not in handlers or constructors != ["()V"] or ("getSlots", "()I") in handlers
            or len(init) != 5 or init[2][0] != "INT"
            or list(init) != [("INSTANCE",), ("LOAD", "0"), init[2], ("INVOKESPECIAL", parent, "<init>", "(I)V"), ("RETURN",)]):
        raise ValueError(f"{owner}: review inventory capacity and constructor")
    if (len(limit) != 3 or limit[1][0] != "INT"
            or list(limit) != [("INSTANCE",), limit[1], ("IRETURN",)]):
        raise ValueError(f"{owner}: review dynamic slot limit")
    slots, count = int(init[2][1]), int(limit[1][1])
    if not 1 <= slots <= 65535 or not 1 <= count <= 99:
        raise ValueError(f"{owner}: unsupported inventory size or slot limit")
    return dict(slots=slots, limit=count)


# Additional actual inventory constructors: distinguish logical declared
# capacity from mutable saved contents, and prove paired banks use the same
# literal on their real hand-off path.
SMART_INVENTORY = "com/simibubi/create/foundation/item/SmartInventory"
SMART_STACKS = SMART_INVENTORY + "$SyncedStackHandler"
SMART_CONTAINER = "com/simibubi/create/foundation/blockEntity/ItemHandlerContainer"
SYNCED_BE = "com/simibubi/create/foundation/blockEntity/SyncedBlockEntity"
HANDLER = "net/neoforged/neoforge/items/ItemStackHandler"
HANDLER_IFACE = "net/neoforged/neoforge/items/IItemHandlerModifiable"
HANDLER_VIEW = "net/neoforged/neoforge/items/IItemHandler"
MC_SIMPLE_CONTAINER = "net/minecraft/world/SimpleContainer"
RS_ROOT = "com/refinedmods/refinedstorage/"
RS_CONTAINER = RS_ROOT + "common/api/support/resource/ResourceContainer"
RS_RESOURCE = RS_ROOT + "api/resource/ResourceAmount"
RS_KEY = RS_ROOT + "api/resource/ResourceKey"
RS_FILTER = RS_ROOT + "common/support/FilterWithFuzzyMode"
RS_FACTORY = RS_ROOT + "common/api/support/resource/ResourceFactory"
RS_API = RS_ROOT + "common/api/RefinedStorageApi"
MC_ITEM = "net/minecraft/world/item/ItemStack"
MC_LIST = "net/minecraft/core/NonNullList"
MC_RANDOM_CONTAINER = "net/minecraft/world/level/block/entity/RandomizableContainerBlockEntity"


def class_name(value):
    return isinstance(value, str) and bool(re.fullmatch(r"[\w$]+(?:/[\w$]+)+", value))


def width_pair_rule(rule):
    kind = rule.get("kind")
    if kind == "smart_inventory_pair":
        return (set(rule) == {"kind", "owner", "delegate", "fields"}
                and all(class_name(rule[k]) for k in ("owner", "delegate"))
                and isinstance(rule["fields"], list) and len(rule["fields"]) == 2
                and all(isinstance(f, str) and re.fullmatch(r"[\w$]+", f) for f in rule["fields"])
                and len(set(rule["fields"])) == 2)
    if kind == "resource_array_pair":
        return (set(rule) == {"kind", "owner", "delegate", "container"}
                and all(class_name(rule[k]) for k in ("owner", "delegate", "container"))
                and len({rule[k] for k in ("owner", "delegate", "container")}) == 3)
    return False


def one_constructor(methods, owner, desc=None):
    choices = [(key[2], body) for key, body in owner_method_items(methods, owner, "<init>")
               if desc is None or key[2] == desc]
    if len(choices) != 1 or not straight_constructor(choices[0][1]):
        raise ValueError(f"{owner}: expected a single reviewed inventory constructor")
    return choices[0][1]


def direct_parent(methods, owner, parent):
    return len(list(owner_method_items(methods, owner, "<type>"))) == 1 and (
        owner, "<type>", parent) in methods


def bounded_width(op):
    if len(op) != 2 or op[0] != "INT" or not op[1].isdigit() or not 1 <= int(op[1]) <= 127:
        raise ValueError("expected a bounded literal inventory width")
    return int(op[1])


def unique_width_assignment(body, field, prefix, tail):
    """Select one exact width operand adjacent to its owning field store."""
    if body.count(field) != 1:
        raise ValueError("expected one physical inventory assignment")
    end = body.index(field)
    at = end - len(tail) - 1
    if at < len(prefix) or body[at-len(prefix):at] != prefix or body[at+1:end] != tail:
        raise ValueError("inventory allocation or owning receiver changed")
    return bounded_width(body[at])


def logical_empty_list_width(methods, rule):
    owner, field = rule["field"]
    if not direct_parent(methods, owner, MC_RANDOM_CONTAINER):
        raise ValueError(f"{owner}: expected an actual container block entity")
    body = one_constructor(methods, owner)
    # The logical getContainerSize contract is fixed even though this owner
    # deliberately replaces its backing NonNullList during load/setItems.
    # Selected logical contracts use one complete mapped or Forge SRG 1.20.1
    # alias tuple. Never combine an allocation from one mapping with another
    # getter, or accept an ambiguous same-owner declaration.
    aliases = {
        "getContainerSize": ("EMPTY", "withSize"),
        "m_6643_": ("f_41583_", "m_122780_"),
    }
    getters = [(name, methods[owner, name, "()I"]) for name in aliases
               if (owner, name, "()I") in methods]
    if len(getters) != 1:
        raise ValueError(f"{owner}: expected one literal logical container size")
    name, getter = getters[0]
    if len(getter) != 3 or getter[:1] != [("INSTANCE",)] or getter[-1:] != [("IRETURN",)]:
        raise ValueError(f"{owner}: expected literal logical container size")
    logical = bounded_width(getter[1])
    empty, allocate = aliases[name]
    dest = ("PUTFIELD", owner, field, f"L{MC_LIST};")
    tail = [("GETSTATIC", MC_ITEM, empty, f"L{MC_ITEM};"),
            ("INVOKESTATIC", MC_LIST, allocate, f"(ILjava/lang/Object;)L{MC_LIST};")]
    allocated = unique_width_assignment(body, dest, [("LOAD", "0")], tail)
    if allocated != logical:
        raise ValueError(f"{owner}: constructor and logical inventory size differ")
    return logical


def smart_inventory_pair_width(methods, rule):
    owner, delegate = rule["owner"], rule["delegate"]
    inp, out = rule["fields"]
    smart, sync, bridge = SMART_INVENTORY, SMART_STACKS, SMART_CONTAINER
    be, handler = f"L{SYNCED_BE};", f"L{HANDLER_IFACE};"
    src = one_constructor(methods, owner)
    if not (direct_parent(methods, delegate, smart) and direct_parent(methods, smart, bridge)
            and direct_parent(methods, sync, HANDLER)):
        raise ValueError("smart inventory forwarding hierarchy changed")
    pair = [(inp, f"L{delegate};"), (out, f"L{smart};")]
    if any(op[:3] == ("PUTFIELD", owner, field) for key, ops in owner_method_items(methods, owner)
           if key[1] != "<init>" for op in ops for field, _ in pair):
        raise ValueError("paired inventory is reassigned outside construction")
    prefix = [("LOAD", "0"), ("NEW", delegate), ("DUP",)]
    create = [("LOAD", "0"), ("INVOKESPECIAL", delegate, "<init>", f"(IL{owner};)V")]
    input_size = unique_width_assignment(src, ("PUTFIELD", owner, *pair[0]), prefix, create)
    dest = ("PUTFIELD", owner, *pair[1])
    if src.count(dest) != 1:
        raise ValueError("expected one output bank assignment")
    end = src.index(dest)
    # javac can reference the inherited fluent method under the allocating
    # subclass. Both targets must resolve to the exact same SmartInventory
    # receiver, and neither operation may alter the actual backing width.
    if end < 3:
        raise ValueError("missing output inventory configuration")
    forbid, stack_limit, cap = src[end-3:end]
    if (forbid not in [("INVOKEVIRTUAL", cls, "forbidInsertion", f"()L{smart};") for cls in (delegate, smart)]
            or stack_limit != ("INT", "64")
            or cap != ("INVOKEVIRTUAL", smart, "withMaxStackSize", f"(I)L{smart};")):
        raise ValueError("review changed output bank fluent configuration")
    output_size = unique_width_assignment(src, dest, prefix, create + [forbid, stack_limit, cap])
    if input_size != output_size:
        raise ValueError("paired inventory widths differ")
    if any((delegate, name, desc) in methods for name, desc in (
            ("forbidInsertion", f"()L{smart};"), ("withMaxStackSize", f"(I)L{smart};"), ("getSlots", "()I"))):
        raise ValueError("inventory delegate shadows the reviewed width or configuration")
    if methods.get((smart, "forbidInsertion", f"()L{smart};")) != [
            ("INSTANCE",), ("LOAD", "0"), ("INT", "0"), ("PUTFIELD", smart, "insertionAllowed", "Z"),
            ("LOAD", "0"), ("ARETURN",)]:
        raise ValueError("output insertion configuration changed")
    if methods.get((smart, "withMaxStackSize", f"(I)L{smart};")) != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", smart, "stackSize", "I"),
            ("LOAD", "0"), ("GETFIELD", smart, "wrapped", f"L{sync};"), ("LOAD", "1"),
            ("PUTFIELD", sync, "stackSize", "I"), ("LOAD", "0"), ("ARETURN",)]:
        raise ValueError("output stack limit changes the backing inventory")
    if one_constructor(methods, delegate, f"(IL{owner};)V") != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("INT", "64"), ("INT", "1"),
            ("INVOKESPECIAL", smart, "<init>", f"(I{be}IZ)V"),
            ("LOAD", "0"), ("LOAD", "2"), ("PUTFIELD", delegate, "blockEntity", f"L{owner};"), ("RETURN",)]:
        raise ValueError("inventory delegate does not forward the actual width")
    if one_constructor(methods, smart, f"(I{be}IZ)V") != [
            ("INSTANCE",), ("LOAD", "0"), ("NEW", sync), ("DUP",), ("LOAD", "1"),
            ("LOAD", "2"), ("LOAD", "4"), ("LOAD", "3"),
            ("INVOKESPECIAL", sync, "<init>", f"(I{be}ZI)V"),
            ("LOAD", "3"), ("LOAD", "4"), ("INVOKESPECIAL", smart, "<init>", f"({handler}IZ)V"),
            ("RETURN",)]:
        raise ValueError("smart inventory does not allocate its actual sized handler")
    holder = one_constructor(methods, smart, f"({handler}IZ)V")
    if holder != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"),
            ("INVOKESPECIAL", bridge, "<init>", f"({handler})V"),
            ("LOAD", "0"), ("LOAD", "3"), ("PUTFIELD", smart, "stackNonStackables", "Z"),
            ("LOAD", "0"), ("INT", "1"), ("PUTFIELD", smart, "insertionAllowed", "Z"),
            ("LOAD", "0"), ("INT", "1"), ("PUTFIELD", smart, "extractionAllowed", "Z"),
            ("LOAD", "0"), ("LOAD", "2"), ("PUTFIELD", smart, "stackSize", "I"),
            ("LOAD", "0"), ("LOAD", "1"), ("CHECKCAST", sync),
            ("PUTFIELD", smart, "wrapped", f"L{sync};"), ("RETURN",)]:
        raise ValueError("smart inventory does not install its actual handler without changing width")
    if (one_constructor(methods, bridge, f"({handler})V") != [
            ("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
            ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", bridge, "inv", handler), ("RETURN",)]
            or ("INSTANCE", "inv", handler) not in methods.get((bridge, "<fields>", "-"), ())):
        raise ValueError("actual immutable item handler receiver changed")
    underlying = one_constructor(methods, sync, f"(I{be}ZI)V")
    if (underlying[:6] != [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"),
                           ("INVOKESPECIAL", HANDLER, "<init>", "(I)V"), ("LOAD", "0"), ("LOAD", "0")]
            or len(underlying) != 18
            or underlying[6][:3] != ("LAMBDA", "test", f"(L{sync};)Ljava/util/function/BiPredicate;")
            or underlying[7:] != [
                ("PUTFIELD", sync, "isValid", "Ljava/util/function/BiPredicate;"),
                ("LOAD", "0"), ("LOAD", "2"), ("PUTFIELD", sync, "blockEntity", be),
                ("LOAD", "0"), ("LOAD", "3"), ("PUTFIELD", sync, "stackNonStackables", "Z"),
                ("LOAD", "0"), ("LOAD", "4"), ("PUTFIELD", sync, "stackSize", "I"), ("RETURN",)]
            or (sync, "getSlots", "()I") in methods):
        raise ValueError("underlying handler width is not forwarded unchanged")
    getter = methods.get((smart, "getSlots", "()I"), [])
    holder_ctor = (bridge, "<init>", f"({handler})V")
    if (any(op[0] == "PUTFIELD" and len(op) == 4 and op[2:] == ("inv", handler)
            for cls in (bridge, smart, sync, delegate, owner)
            for key, ops in owner_method_items(methods, cls) if key != holder_ctor for op in ops)
            or any(op[:2] == ("INSTANCE", "inv") for cls in (smart, delegate)
                   for op in methods.get((cls, "<fields>", "-"), ()))
            or not any(getter == [("INSTANCE",), ("LOAD", "0"), ("GETFIELD", cls, "inv", handler),
                                  ("INVOKEINTERFACE", HANDLER_IFACE, "getSlots", "()I"), ("IRETURN",)]
                       for cls in (bridge, smart))):
        raise ValueError("smart inventory size is not the original handler size")
    return input_size


def resource_array_pair_width(methods, rule):
    owner, delegate, container = (rule[k] for k in ("owner", "delegate", "container"))
    resource, factory, filt = f"L{RS_CONTAINER};", f"L{RS_FACTORY};", f"L{RS_FILTER};"
    api = f"L{RS_API};"
    desc = f"(ILjava/util/function/ToLongFunction;{factory}Ljava/util/Set;)V"
    quota = [("LAMBDA", "applyAsLong", "()Ljava/util/function/ToLongFunction;", "STATIC",
              owner, "getTransferQuota", f"(L{RS_KEY};)J"),
             ("GETSTATIC", RS_API, "INSTANCE", api),
             ("INVOKEINTERFACE", RS_API, "getItemResourceFactory", f"(){factory}"),
             ("GETSTATIC", RS_API, "INSTANCE", api),
             ("INVOKEINTERFACE", RS_API, "getAlternativeResourceFactories", "()Ljava/util/Set;")]
    first = methods.get((owner, "createFilterContainer", f"(){resource}"), [])
    second = methods.get((owner, "createExportedResourcesContainer", f"({filt})L{delegate};"), [])
    if (first[:3] != [("STATIC",), ("NEW", container), ("DUP",)]
            or first[4:] != quota + [("INVOKESPECIAL", container, "<init>", desc), ("ARETURN",)]
            or second[:3] != [("STATIC",), ("NEW", delegate), ("DUP",)]
            or second[4:] != [("LOAD", "0"), ("INVOKESPECIAL", delegate, "<init>", f"(I{filt})V"), ("ARETURN",)]):
        raise ValueError("resource bank factory no longer creates the selected sized banks")
    width = bounded_width(first[3])
    if bounded_width(second[3]) != width or not direct_parent(methods, delegate, container):
        raise ValueError("paired resource bank sizes differ or the backing class changed")
    if one_constructor(methods, delegate, f"(I{filt})V") != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), *quota,
            ("INVOKESPECIAL", container, "<init>", desc), ("LOAD", "0"), ("LOAD", "2"),
            ("PUTFIELD", delegate, "filter", filt), ("RETURN",)]:
        raise ValueError("exported resources do not forward the selected capacity")
    backing = one_constructor(methods, container, desc)
    for name, cls in (("slots", RS_RESOURCE), ("stackRepresentations", MC_ITEM)):
        field = ("PUTFIELD", container, name, f"[L{cls};")
        if (("INSTANCE", name, f"[L{cls};") not in methods.get((container, "<fields>", "-"), ())
                or backing.count(field) != 1
                or backing[backing.index(field)-3:backing.index(field)] != [
                    ("LOAD", "0"), ("LOAD", "1"), ("ARRAY", cls)]):
            raise ValueError("resource container is not allocated from its actual size argument")
    if methods.get((container, "size", "()I")) != [
            ("INSTANCE",), ("LOAD", "0"), ("GETFIELD", container, "slots", f"[L{RS_RESOURCE};"),
            ("ARRAYLENGTH",), ("IRETURN",)]:
        raise ValueError("resource size is not the actual allocated array length")
    if (delegate, "size", "()I") in methods or not any(methods.get((delegate, "getSlots", "()I")) == [
            ("INSTANCE",), ("LOAD", "0"), ("INVOKEVIRTUAL", cls, "size", "()I"), ("IRETURN",)]
               for cls in (delegate, container)):
        raise ValueError("exported resources no longer use the actual resource size")
    # Prove real ownership, not a similarly named uncalled factory.
    ctor = one_constructor(methods, owner)
    filter_field = ("PUTFIELD", owner, "filter", filt)
    exports_field = ("PUTFIELD", owner, "exportedResources", f"L{delegate};")
    initial = ("INVOKESTATIC", owner, "createFilterContainer", f"(){resource}")
    wrap = ("INVOKESTATIC", RS_FILTER, "create", f"({resource}Ljava/lang/Runnable;){filt}")
    export = ("INVOKESTATIC", owner, "createExportedResourcesContainer", f"({filt})L{delegate};")
    declarations = methods.get((owner, "<fields>", "-"), ())
    if (("INSTANCE", "filter", filt) not in declarations
            or ("INSTANCE", "exportedResources", f"L{delegate};") not in declarations
            or any(ctor.count(op) != 1 for op in (filter_field, exports_field, initial, wrap, export))):
        raise ValueError("resource bank factories are not installed exactly once")
    start, end = ctor.index(initial), ctor.index(filter_field)
    if (end != start + 4 or ctor[start-1] != ("LOAD", "0") or ctor[start+1] != ("LOAD", "0")
            or ctor[start+2][:3] != ("LAMBDA", "run", f"(L{owner};)Ljava/lang/Runnable;")
            or ctor[start+3] != wrap):
        raise ValueError("filter bank is not installed into the actual owner")
    at = ctor.index(exports_field)
    if ctor[at-4:at] != [("LOAD", "0"), ("LOAD", "0"),
                         ("GETFIELD", owner, "filter", filt), export]:
        raise ValueError("exported resource bank is not installed into the actual owner")
    wrapper = methods.get((RS_FILTER, "create", f"({resource}Ljava/lang/Runnable;){filt}"), [])
    sig = f"({resource}Ljava/lang/Runnable;Ljava/util/function/Consumer;Ljava/util/function/Consumer;)V"
    if wrapper != [("STATIC",), ("NEW", RS_FILTER), ("DUP",), ("LOAD", "0"), ("LOAD", "1"),
                   ("ACONST_NULL",), ("ACONST_NULL",), ("INVOKESPECIAL", RS_FILTER, "<init>", sig), ("ARETURN",)]:
        raise ValueError("resource filter no longer passes the actual selected bank")
    wrap_init = one_constructor(methods, RS_FILTER, sig)
    actual = ("PUTFIELD", RS_FILTER, "filterContainer", resource)
    if (("INSTANCE", "filterContainer", resource) not in methods.get((RS_FILTER, "<fields>", "-"), ())
            or wrap_init.count(actual) != 1 or wrap_init[wrap_init.index(actual)-2:wrap_init.index(actual)] != [
            ("LOAD", "0"), ("LOAD", "1")]
            or methods.get((RS_FILTER, "getFilterContainer", f"(){resource}")) != [
                ("INSTANCE",), ("LOAD", "0"), ("GETFIELD", RS_FILTER, "filterContainer", resource), ("ARETURN",)]):
        raise ValueError("resource filter does not retain the actual selected bank")
    return width


def width_rules(raw):
    if not isinstance(raw, dict) or len(raw) > 24:
        raise ValueError("expected bounded constructor width rules")
    destinations = set()
    for name, rule in raw.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                or not isinstance(rule, dict)):
            raise ValueError("invalid constructor width rule")
        if rule.get("kind") in ("smart_inventory_pair", "resource_array_pair"):
            if not width_pair_rule(rule):
                raise ValueError("invalid paired inventory capacity rule")
            fields = rule.get("fields", ["filter", "exportedResources"])
            for field in fields:
                key = (rule["owner"], field)
                if key in destinations:
                    raise ValueError("duplicate physical inventory field")
                destinations.add(key)
            continue
        if "field" in rule:
            field, kind = rule["field"], rule.get("kind")
            if (not isinstance(field, list) or len(field) != 2
                    or not all(isinstance(part, str) for part in field)
                    or not re.fullmatch(r"[\w$]+(?:/[\w$]+)+", field[0])
                    or not re.fullmatch(r"[\w$]+", field[1])
                    or kind not in ("item_handler", "forwarded_container", "fixed_empty_list", "logical_empty_list",
                                    "anonymous_item_handler")
                    or set(rule) != ({"field", "kind", "delegate"} if kind in {
                        "forwarded_container", "anonymous_item_handler"} else {"field", "kind"})):
                raise ValueError("invalid physical inventory field")
            if tuple(field) in destinations:
                raise ValueError("duplicate physical inventory field")
            destinations.add(tuple(field))
            if kind in {"forwarded_container", "anonymous_item_handler"}:
                suffix = r"\$[1-9][0-9]*" if kind == "anonymous_item_handler" else r"\$[\w$]+"
                if (not isinstance(rule["delegate"], str)
                        or not re.fullmatch(re.escape(field[0]) + suffix, rule["delegate"])):
                    raise ValueError("inventory delegate must be nested in the reviewed owner")
            continue
        if (not {"methods", "constructor"} <= rule.keys()
                or rule.keys() - {"methods", "constructor", "store"}):
            raise ValueError("invalid constructor width rule")
        witnesses, constructor = rule["methods"], rule["constructor"]
        if (not isinstance(witnesses, list) or not 1 <= len(witnesses) <= 12
                or not all(isinstance(row, list) and len(row) == 4
                           and all(isinstance(v, str) and v for v in row)
                           and re.fullmatch(r"[0-9a-f]{64}", row[3]) for row in witnesses)
                or witnesses[0][1] != "<init>"
                or len({tuple(row[:3]) for row in witnesses}) != len(witnesses)
                or not isinstance(constructor, list) or len(constructor) != 2
                or not all(isinstance(v, str) and v for v in constructor)
                or not re.fullmatch(r"\([^()]*I\)V", constructor[1])):
            raise ValueError("expected exact constructor and ordered method witnesses")
        if "store" in rule and (not isinstance(rule["store"], list) or len(rule["store"]) != 3
                                or not all(isinstance(v, str) and v for v in rule["store"])
                                or rule["store"][0] != witnesses[0][0]):
            raise ValueError("expected assignment to the reviewed owner")
    return raw


def width_sources(rule):
    if rule.get("kind") == "smart_inventory_pair":
        return [rule["owner"], rule["delegate"], SMART_INVENTORY, SMART_STACKS, SMART_CONTAINER]
    if rule.get("kind") == "resource_array_pair":
        return [rule["owner"], rule["delegate"], rule["container"], RS_FILTER]
    if "field" in rule:
        return [rule["field"][0]] + ([rule["delegate"]] if "delegate" in rule else [])
    return [row[0] for row in rule["methods"]]


def straight_constructor(body):
    return (bool(body) and body[0] == ("INSTANCE",) and body[-1] == ("RETURN",)
            and straight_line(body[1:]))


def assigned_width(methods, rule):
    """Recognize the physical field's constructor, not an unrelated literal in the same method."""
    owner, field = rule["field"]

    def init(cls):
        choices = [(key[2], ops) for key, ops in owner_method_items(methods, cls, "<init>")]
        if len(choices) != 1 or not straight_constructor(choices[0][1]):
            raise ValueError(f"{cls}: expected a single straight-line constructor")
        return choices[0]

    _, body = init(owner)
    write = ("PUTFIELD", owner, field)
    if any(op[:3] == write for key, ops in owner_method_items(methods, owner)
           if key[1] != "<init>" for op in ops):
        raise ValueError(f"{owner}.{field}: inventory is reassigned outside construction")
    writes = [i for i, op in enumerate(body) if op[:3] == write]
    if len(writes) != 1:
        raise ValueError(f"{owner}.{field}: expected one physical inventory assignment")
    at, = writes
    prefix = [("LOAD", "0")]
    if rule["kind"] == "fixed_empty_list":
        storage = "net/minecraft/core/NonNullList"
        item = "net/minecraft/world/item/ItemStack"
        tail = [("GETSTATIC", item, "f_41583_", f"L{item};"),
                ("INVOKESTATIC", storage, "m_122780_", f"(ILjava/lang/Object;)L{storage};")]
    else:
        storage = "net/neoforged/neoforge/items/ItemStackHandler"
        cls = rule.get("delegate", storage)
        prefix.extend((("NEW", cls), ("DUP",)))
        desc = "(I)V"
        if "delegate" in rule:
            storage = "net/minecraft/world/SimpleContainer"
            desc = f"(L{owner};I)V"
            expected = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"),
                        ("INVOKESPECIAL", storage, "<init>", "(I)V"), ("RETURN",)]
            if init(cls) != (desc, expected):
                raise ValueError(f"{cls}: inventory size is not forwarded to SimpleContainer")
            prefix.append(("LOAD", "0"))
        tail = [("INVOKESPECIAL", cls, "<init>", desc)]
    tail.append(("PUTFIELD", owner, field, f"L{storage};"))
    i = at + 1 - len(tail) - 1
    if (i < len(prefix) or body[i-len(prefix):i] != prefix or body[i+1:at+1] != tail
            or len(body[i]) != 2 or body[i][0] != "INT" or not 1 <= int(body[i][1]) <= 127):
        raise ValueError(f"{owner}.{field}: unproved fixed inventory capacity")
    return int(body[i][1])


def anonymous_item_handler_width(methods, rule):
    """Prove an owned anonymous NeoForge handler's original constructor width.

    The enclosing object and captured reference arguments may occur around the
    literal int. Only direct forwarding to the real external ItemStackHandler
    constructor is admitted. This does not infer a dynamic resize/save policy.
    """
    owner, field = rule["field"]
    delegate = rule["delegate"]

    def constructor(cls):
        choices = [(key[2], body) for key, body in owner_method_items(methods, cls, "<init>")]
        if len(choices) != 1 or not straight_constructor(choices[0][1]):
            raise ValueError(f"{cls}: expected one straight-line anonymous inventory constructor")
        desc, body = choices[0]
        params = method_parameters(desc)
        if params is None or not desc.endswith(")V"):
            raise ValueError(f"{cls}: invalid inventory constructor descriptor")
        return desc, params, body

    owner_desc, owner_params, body = constructor(owner)
    desc, params, forward = constructor(delegate)
    if (not direct_parent(methods, delegate, HANDLER)
            or not 2 <= len(params) <= 4 or params[0] != f"L{owner};"
            or params.count("I") != 1
            or any(kind != "I" and not kind.startswith("L") for kind in params)):
        raise ValueError("anonymous inventory delegate is not a direct bounded ItemStackHandler")
    # The selected owner field, not another nearby constructor literal, is
    # the actual inventory. Preserve the identity of its receiver.
    def one_field_write(cls, member):
        # The existing settings view includes mutable declarations and exact
        # writes/constant-pool setter handles even outside recognized methods.
        writes = methods.get((cls, "<writes>", "-"), ())
        return (writes.count(member) == 1 and sum(
            op[0] in {"PUTFIELD", "SETTER"} and op[1:3] == member[1:3] for op in writes
        ) == 1)

    store = ("PUTFIELD", owner, field, f"L{HANDLER};")
    declared_owner = methods.get((owner, "<fields>", "-"), ())
    if (not any((kind, field, store[3]) in declared_owner for kind in ("INSTANCE", "MUTABLE"))
            or not one_field_write(owner, store)
            or sum(op[:3] == store[:3] for op in body) != 1 or body.count(store) != 1
            or any(op[:2] in {("STORE", "0"), ("INC", "0")} for op in body)
            or any(op[:3] == store[:3] for key, ops in owner_method_items(methods, owner)
                   if key[1] not in {"<init>", "<writes>"} for op in ops)):
        raise ValueError("anonymous inventory owning field or receiver changed")
    end = body.index(store)
    call = ("INVOKESPECIAL", delegate, "<init>", desc)
    start = end - 1 - len(params)
    if (start < 3 or body[end-1] != call or body.count(call) != 1
            or body[start-3:start] != [("LOAD", "0"), ("NEW", delegate), ("DUP",)]
            or body[start] != ("LOAD", "0")):
        raise ValueError("anonymous inventory is not allocated on the reviewed owner")
    caller_locals = dict(zip(map(str, parameter_slots(owner_params, 1)), owner_params, strict=True))
    literal = params.index("I")
    for kind, op in zip(params[1:], body[start+1:end-1], strict=True):
        if kind == "I":
            width = bounded_width(op)
        elif (len(op) != 2 or op[0] != "LOAD" or caller_locals.get(op[1]) != kind
                or any(previous[:2] in {("STORE", op[1]), ("INC", op[1])}
                       for previous in body[:start])):
            raise ValueError("anonymous inventory capture is not an unchanged constructor reference")
    slots = list(map(str, parameter_slots(params, 1)))
    super_call = [("LOAD", "0"), ("LOAD", slots[literal]),
                  ("INVOKESPECIAL", HANDLER, "<init>", "(I)V")]
    captures = {slot: kind for slot, kind in zip(slots, params, strict=True) if kind != "I"}
    declared = methods.get((delegate, "<fields>", "-"), ())
    seen = set()
    null_check = [("DUP",), ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                            "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",)]
    # javac may null-check and discard an otherwise unused enclosing object.
    # It leaves the operand stack exactly as it found it and the caller passed
    # the real non-null owner (LOAD 0), not another captured reference.
    discard_enclosing = [("LOAD", slots[0]), *null_check, ("POP",)]
    pc, calls = 1, 0
    while pc < len(forward) - 1:
        if forward[pc:pc+len(discard_enclosing)] == discard_enclosing:
            if (calls or slots[0] not in captures
                    or any(op[1] == "this$0" for op in declared)):
                raise ValueError("anonymous inventory enclosing guard is not an unused original reference")
            del captures[slots[0]]
            pc += len(discard_enclosing)
            continue
        if forward[pc:pc+3] == super_call:
            calls += 1
            pc += 3
            continue
        if pc + 2 >= len(forward) - 1:
            raise ValueError("incomplete anonymous inventory delegation")
        receiver, value = forward[pc:pc+2]
        member_at = pc + 2
        guarded_enclosing = forward[member_at:member_at+3] == null_check
        if guarded_enclosing:
            # The newer JVM compiler null-checks the enclosing object and
            # leaves the original reference for its synthetic this$0 field.
            member_at += 3
        if member_at >= len(forward) - 1:
            raise ValueError("incomplete anonymous inventory delegation")
        member = forward[member_at]
        if (receiver != ("LOAD", "0") or len(value) != 2 or value[0] != "LOAD"
                or len(member) != 4 or member[:2] != ("PUTFIELD", delegate)
                or captures.get(value[1]) != member[3]
                or ("INSTANCE", member[2], member[3]) not in declared
                or not one_field_write(delegate, member)
                or member[2] in seen
                or guarded_enclosing and (value[1] != slots[0] or member[2] != "this$0")):
            raise ValueError("anonymous inventory delegate does not forward the original literal")
        seen.add(member[2])
        del captures[value[1]]
        pc = member_at + 1
    if calls != 1 or pc != len(forward) - 1:
        raise ValueError("anonymous inventory must forward its one literal exactly once")
    return width


def inventory_limit_rules(raw):
    """Reviewed physical handler/container with a fixed direct maximum stack getter."""
    if not isinstance(raw, dict) or len(raw) > 24:
        raise ValueError("expected bounded inventory limit rules")
    destinations = set()
    for name, rule in raw.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                or not isinstance(rule, dict) or rule.get("kind") not in ("handler", "container")):
            raise ValueError("invalid inventory limit rule")
        kind = rule["kind"]
        keys = {"kind", "owner", "concrete", "field", "constructor"}
        if set(rule) != (keys | {"lineage"} if kind == "container" else keys):
            raise ValueError("expected an exact physical inventory limit witness")
        owner, concrete, field, constructor = (rule[k] for k in ("owner", "concrete", "field", "constructor"))
        if (not class_name(owner) or not class_name(concrete)
                or not isinstance(field, list) or len(field) != 3
                or not class_name(field[0]) or field[0] in {owner, concrete}
                or not isinstance(field[1], str) or not re.fullmatch(r"[\w$]+", field[1])
                or not isinstance(field[2], str)
                or field[2] not in {f"L{owner};", f"L{concrete};", f"L{HANDLER};"}
                or not isinstance(constructor, list) or len(constructor) != 2
                or not isinstance(constructor[0], str) or not constructor[0].endswith(")V")
                or method_parameters(constructor[0]) is None
                or not isinstance(constructor[1], str) or not re.fullmatch(r"[0-9a-f]{64}", constructor[1])):
            raise ValueError("invalid physical inventory limit owner or constructor")
        if tuple(field[:2]) in destinations:
            raise ValueError("duplicate physical inventory limit field")
        destinations.add(tuple(field[:2]))
        if kind == "handler":
            if concrete != owner:
                raise ValueError("inventory handler limit requires its actual concrete owner")
        else:
            lineage = rule["lineage"]
            if (field[2] == f"L{HANDLER};" or not isinstance(lineage, list) or len(lineage) > 3
                    or not all(class_name(cls) for cls in lineage)
                    or len(set(lineage)) != len(lineage)
                    or set(lineage) & {owner, concrete, field[0], MC_SIMPLE_CONTAINER}
                    or concrete != owner and not re.fullmatch(re.escape(field[0]) + r"\$[1-9][0-9]*", concrete)):
                raise ValueError("invalid fixed container ancestry or concrete inventory")
    return raw


def inventory_limit_sources(rule):
    return list(dict.fromkeys([rule["owner"], rule["concrete"], rule["field"][0], *rule.get("lineage", [])]))


def inventory_limit(methods, rule):
    """Require a typed physical inventory, exact assigned construction, and no dynamic getter."""
    owner, concrete, field = (rule[k] for k in ("owner", "concrete", "field"))
    caller, member, field_type = field
    store = ("PUTFIELD", *field)
    desc, proof = rule["constructor"]
    body = methods.get((caller, "<init>", desc), ())
    if (not body or body[0] != ("INSTANCE",)
            or hashlib.sha256(json.dumps(body, separators=(",", ":")).encode()).hexdigest() != proof):
        raise ValueError("review changed physical inventory limit constructor")
    fields = methods.get((caller, "<fields>", "-"), ())
    writes = methods.get((caller, "<writes>", "-"), ())
    if (not any((kind, member, field_type) in fields for kind in ("INSTANCE", "MUTABLE"))
            or writes.count(store) != 1
            or sum(op[0] in {"PUTFIELD", "SETTER"} and op[1:3] == store[1:3] for op in writes) != 1
            or body.count(store) != 1
            or any(op[:2] in {("STORE", "0"), ("INC", "0")} for op in body)):
        raise ValueError("inventory limit field is not one exact physical assignment")
    allocation = ("NEW", concrete)
    end = body.index(store)
    if (body.count(allocation) != 1 or end < 3
            or body[end-1][:3] != ("INVOKESPECIAL", concrete, "<init>")
            or len(body[end-1]) != 4
            or (concrete, "<init>", body[end-1][3]) not in methods):
        raise ValueError("inventory limit is not assigned from the actual concrete constructor")
    start = body.index(allocation)
    if (start < 1 or start + 2 >= end or body[start-1] != ("LOAD", "0")
            or body[start+1] != ("DUP",) or not straight_line(body[1:end+1])):
        raise ValueError("inventory limit allocation does not preserve its owning receiver")
    # The actual field allocation forwards only its own enclosing instance,
    # bounded literal sizes and (for the vanilla container) its live level
    # supplier. Do not accept a matching NEW/PUTFIELD with manipulated operands.
    params = method_parameters(body[end-1][3])
    if params is None:
        raise ValueError("invalid physical inventory limit allocation descriptor")
    arguments = body[start+2:end-1]
    at = 0
    for param in params:
        if at >= len(arguments):
            raise ValueError("incomplete physical inventory limit constructor arguments")
        arg = arguments[at]
        if param == f"L{caller};" and arg == ("LOAD", "0"):
            at += 1
        elif param == "I":
            bounded_width(arg)
            at += 1
        elif param == "Ljava/util/function/Supplier;" and rule["kind"] == "container":
            supplier = ("LAMBDA", "get", f"(L{caller};)Ljava/util/function/Supplier;",
                        "VIRTUAL", "net/minecraft/world/level/block/entity/BlockEntity",
                        "getLevel", "()Lnet/minecraft/world/level/Level;")
            if arguments[at:at+2] != [("LOAD", "0"), supplier]:
                raise ValueError("inventory level supplier is not the actual block entity")
            at += 2
        else:
            raise ValueError("unreviewed physical inventory limit constructor argument")
    if at != len(arguments):
        raise ValueError("unexpected physical inventory limit constructor operands")
    if rule["kind"] == "handler":
        interfaces = methods.get((owner, "<type>", "java/lang/Object"), ())
        if (not direct_parent(methods, owner, HANDLER)
                and not (direct_parent(methods, owner, "java/lang/Object")
                         and any(("IMPLEMENTS", kind) in interfaces for kind in (HANDLER_VIEW, HANDLER_IFACE)))):
            raise ValueError("inventory limit is not a native item handler")
        getters = [("getSlotLimit", "(I)I")]
    else:
        lineage = rule["lineage"]
        if not all(direct_parent(methods, child, parent) for child, parent in
                   zip([owner, *lineage], [*lineage, MC_SIMPLE_CONTAINER], strict=True)):
            raise ValueError("inventory limit is not a native container")
        getters = [("getMaxStackSize", "()I"), ("getMaxStackSize", f"(L{MC_ITEM};)I")]
        if concrete != owner and (not direct_parent(methods, concrete, owner)
                                  or any((concrete, name, desc) in methods for name, desc in getters)):
            raise ValueError("inventory limit concrete container overrides the reviewed getter")
    values = []
    for name, desc in getters:
        code = methods.get((owner, name, desc), ())
        if len(code) != 3 or code[0] != ("INSTANCE",) or code[-1] != ("IRETURN",):
            raise ValueError("review dynamic inventory limit")
        values.append(bounded_width(code[1]))
    if len(set(values)) != 1 or values[0] > 99:
        raise ValueError("review differing inventory limit getters")
    return values[0]


def constructor_width(methods, rule):
    """Extract only a reviewed literal constructor operand with unchanged consumer path."""
    kind = rule.get("kind")
    if kind == "anonymous_item_handler":
        return anonymous_item_handler_width(methods, rule)
    if kind == "smart_inventory_pair":
        return smart_inventory_pair_width(methods, rule)
    if kind == "resource_array_pair":
        return resource_array_pair_width(methods, rule)
    if kind == "logical_empty_list":
        return logical_empty_list_width(methods, rule)
    if "field" in rule:
        return assigned_width(methods, rule)
    keys = [tuple(witness[:3]) for witness in rule["methods"]]
    for key, witness in zip(keys, rule["methods"], strict=True):
        body = methods.get(key)
        if not body or hashlib.sha256(json.dumps(body, separators=(",", ":")).encode()).hexdigest() != witness[3]:
            raise ValueError(f"{key[0]}.{key[1]}: review changed constructor width evidence")
    body = methods[keys[0]]
    if not straight_constructor(body):
        raise ValueError("constructor width source must be a straight-line instance method")
    owner, desc = rule["constructor"]
    call = ("INVOKESPECIAL", owner, "<init>", desc)
    store = ("PUTFIELD", *rule["store"]) if "store" in rule else None
    matches = [body[i - 1] for i in range(1, len(body) - 1) if body[i] == call
               and (store is None or body[i + 1] == store)]
    if store and body.count(store) != 1:
        raise ValueError("constructor width destination must have one assignment")
    if len(matches) != 1 or len(matches[0]) != 2 or matches[0][0] != "INT":
        raise ValueError("expected one unambiguous literal width operand")
    width = int(matches[0][1])
    if not 1 <= width <= 127:
        raise ValueError("unsupported constructor width")
    return width
