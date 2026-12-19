"""Source-level Architectury block-item links; not a placement or native recipe adapter."""

from collections import Counter, defaultdict

from port_classfile import constructor
from port_eggs import ARCH, ARCH_HOLDER, ARCH_TAB, STRING, SUPPLIER
from port_items import PROPS
from port_jar import identifier

REGISTER = ARCH + "DeferredRegister"
KEY = "Lnet/minecraft/resources/ResourceKey;"
REGISTRIES = "net/minecraft/core/registries/Registries"
LOCATION = "Lnet/minecraft/resources/ResourceLocation;"
CREATE = ("INVOKESTATIC", REGISTER, "create", f"({STRING}{KEY})L{REGISTER};")
REGISTER_MARKER = CREATE[3].encode()
ENTER = ("INVOKEVIRTUAL", REGISTER, "register", f"({LOCATION}{SUPPLIER})L{ARCH_HOLDER};")
NAME = ("INVOKESTATIC", LOCATION[1:-1], "fromNamespaceAndPath", f"({STRING}{STRING}){LOCATION}")
BLOCK = "net/minecraft/world/level/block/Block"
BEHAVIOUR = "net/minecraft/world/level/block/state/BlockBehaviour"
PROPERTIES = BEHAVIOUR + "$Properties"
ITEM_TYPES = {"net/minecraft/world/item/BlockItem", "net/minecraft/world/item/PlaceOnWaterBlockItem"}


def final_fields(methods, caller):
    body = methods.get(caller, ())
    if (caller[1:] != ("<clinit>", "()V") or not body or body[0] != ("STATIC",)
            or body[-1] != ("RETURN",) or not all(op[0] not in {"?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"}
                                               and not op[0].startswith(("IF", "GOTO")) for op in body)):
        return set()
    writes = Counter(op[1:] for op in body if op[0] == "PUTSTATIC")
    owner = caller[0]
    return {field for t in methods.get((owner, "<fields>", "-"), ()) if t[0] == "STATIC"
            and writes[(field := (owner, *t[1:]))] == 1}


def registries(methods):
    """Recognize the two exact builtin registry keys with literal namespaces."""
    for caller, code in methods.items():
        sealed = final_fields(methods, caller)
        if not sealed:
            continue
        for i in range(1, len(code) - 3):
            ns, key, create, store = code[i:i + 4]
            if (ns[0] == "STRING" and identifier(ns[1]) and ns[1] != "minecraft"
                    and key[:2] == ("GETSTATIC", REGISTRIES) and key[2] in ("BLOCK", "ITEM") and key[3] == KEY
                    and create == CREATE and store[0] == "PUTSTATIC" and store[3] == f"L{REGISTER};"
                    and store[1:] in sealed):
                yield store[1:], (ns[1], key[2].lower())


def declaration(row, methods, roots):
    """Follow exactly one static wrapper with an unchanged registration name and supplier."""
    caller = row["caller"]
    wrap = row["register"]
    if (row.get("shape") != "supplier" or row.get("review") or wrap[0] != caller[0]
            or wrap[2] != f"({STRING}{SUPPLIER})L{ARCH_HOLDER};"):
        return
    body = methods.get(wrap, ())
    if len(body) not in (8, 10) or body[0] != ("STATIC",) or body[1][0] != "GETSTATIC":
        return
    root = roots.get(body[1][1:])
    if not root:
        return
    ns, kind = root
    if (body[2:7] != [("STRING", ns), ("LOAD", "0"), NAME, ("LOAD", "1"), ENTER]
            or body[7:] not in ([("ARETURN",)], [("STORE", "2"), ("LOAD", "2"), ("ARETURN",)])):
        return
    code = methods.get(caller, ())
    fields = final_fields(methods, caller)
    candidate = []
    for i in range(1, len(code) - 3):
        key, handle, call, store = code[i:i + 4]
        if (key == ("STRING", row["path"]) and all(identifier(part) for part in row["path"].split("/"))
                and handle == ("LAMBDA", "get", "()" + SUPPLIER, "STATIC", *row["factory"])
                and call == ("INVOKESTATIC", *wrap) and store[0] == "PUTSTATIC" and store[3] == f"L{ARCH_HOLDER};"
                and store[1:] in fields):
            candidate.append(store[1:])
    if len(candidate) == 1:
        return kind, f"{ns}:{row['path']}", candidate[0], body[1][1:]


def item_holder(row, methods):
    """Extract a holder consumed as the exact first argument of a direct block item."""
    name = row["constructor"]
    if name not in ITEM_TYPES:
        return
    code = methods.get(row["factory"], ())
    if (len(code) not in (11, 13) or code[:3] != [("STATIC",), ("NEW", name), ("DUP",)]
            or code[3][0] != "GETSTATIC" or code[3][3] != f"L{ARCH_HOLDER};"
            or code[4:9] != [("INVOKEINTERFACE", ARCH_HOLDER, "get", "()Ljava/lang/Object;"),
                             ("CHECKCAST", BLOCK), *constructor(PROPS)]
            or code[-2:] != [("INVOKESPECIAL", name, "<init>", f"(L{BLOCK};L{PROPS};)V"), ("ARETURN",)]):
        return
    sources = []
    if len(code) == 13:
        field, use = code[9:11]
        if (field[0] != "GETSTATIC" or field[3] != f"L{ARCH_HOLDER};"
                or use != ("INVOKEVIRTUAL", PROPS, "arch$tab", f"({ARCH_TAB})L{PROPS};")):
            return
        sources.append(field[1:])
    return code[3][1:], dict(property_field_reads=sources)


def lily_profile(row, methods):
    """Recognize the existing lily-pad property copy, not its interaction behavior."""
    owner = BLOCK.removesuffix("Block") + "WaterlilyBlock"
    code = methods.get(row["factory"], ())
    if row["constructor"] != owner or len(code) != 8:
        return
    static, new, dup, base, copier, builder, init, end = code
    if (static != ("STATIC",) or new != ("NEW", owner) or dup != ("DUP",)
            or base != ("GETSTATIC", BLOCK.removesuffix("Block") + "Blocks", "LILY_PAD", f"L{BLOCK};")
            or copier[:2] != ("INVOKESTATIC", row["factory"][0])
            or copier[3] != f"(L{BLOCK};)L{PROPERTIES};"
            or builder != ("INVOKEVIRTUAL", PROPERTIES, "noCollission", f"()L{PROPERTIES};")
            or init != ("INVOKESPECIAL", owner, "<init>", f"(L{PROPERTIES};)V") or end != ("ARETURN",)):
        return
    if methods.get(copier[1:]) == [
            ("STATIC",), ("LOAD", "0"),
            ("INVOKESTATIC", PROPERTIES, "ofFullCopy", f"(L{BEHAVIOUR};)L{PROPERTIES};"), ("ARETURN",)]:
        return dict(template="minecraft:lily_pad", property_calls=["noCollission"], copy_method=copier[1:])


def links(rows, methods, hashes):
    roots = dict(registries(methods))
    if not roots:
        return []
    provenance = [(row, found) for row in rows if (found := declaration(row, methods, roots))]
    return join_declarations(provenance, methods, hashes, item_holder, lily_profile)


def join_declarations(provenance, methods, hashes, read_inputs, block_profile=None):
    """Join registrations by exact holder identity, never an equal block and item name."""
    blocks = defaultdict(list)
    for row, (kind, key, field, reg) in provenance:
        if kind == "block":
            blocks[field].append((row, key, reg))
    seen = Counter((kind, key) for _, (kind, key, _, _) in provenance)
    witnesses = []
    for item, (kind, key, field, reg) in provenance:
        if kind != "item" or seen[kind, key] != 1 or not (inputs := read_inputs(item, methods)):
            continue
        holder, details = inputs
        if len(blocks[holder]) != 1:
            continue
        block, target, block_reg = blocks[holder][0]
        ns, path = target.split(":")
        item_ns, item_path = key.split(":")
        if seen["block", target] != 1 or ns != item_ns:
            continue
        assets = {p: hashes.get(("assets", p)) for p in (f"assets/{ns}/blockstates/{path}.json",
                  f"assets/{ns}/models/block/{path}.json", f"assets/{item_ns}/models/item/{item_path}.json")}
        if not all(assets.values()) or not all(r.get("factory_source") for r in (item, block)):
            continue
        proof = dict(item=key, block=target, holder=holder, item_field=field, block_registry=block_reg,
                     item_registry=reg, item_type=item["constructor"], block_type=block["constructor"],
                     item_factory=item["factory"], block_factory=block["factory"],
                     source_sha256=[item["factory_source"], block["factory_source"]],
                     assets=assets, **details,
                     review="paired Java constructors; placement, drops and native registration require review")
        if block_profile and (profile := block_profile(block, methods)):
            proof["block_properties"] = profile
        witnesses.append(proof)
    return witnesses
