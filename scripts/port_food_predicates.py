"""Recognize complete JVM isFood predicates, including short-circuit item choices."""

from port_tempt import ITEM, TAG, VANILLA

STACK = ITEM + "Stack"
BLOCK = "net/minecraft/world/level/block/Block"
TAMABLE = "net/minecraft/world/entity/TamableAnimal"
GET_ITEM = {("INVOKEVIRTUAL", STACK, name, f"()L{ITEM};") for name in ("getItem", "m_41720_")}
IS_ITEM = {("INVOKEVIRTUAL", STACK, name, f"(L{ITEM};)Z") for name in ("is", "m_150930_")}
IS_TAG = {("INVOKEVIRTUAL", STACK, name, f"({TAG})Z") for name in ("is", "m_204117_")}
AS_ITEM = {("INVOKEVIRTUAL", BLOCK, name, f"()L{ITEM};") for name in ("asItem", "m_5456_")}


def vanilla_tame(owner, parents, methods):
    """A same-named method on an unrelated class or mod override needs review."""
    seen = set()
    while owner != TAMABLE:
        if owner not in parents or owner in seen:
            return False
        if any((owner, "<tameOverride>", name) in methods for name in ("isTame", "m_21824_")):
            return False
        seen.add(owner)
        owner = parents[owner]
    return True


def item(field, suffix, holders):
    if field[0] == ITEM + "s" and field[2] == f"L{ITEM};" and field[1] in VANILLA and not suffix:
        return "minecraft:" + VANILLA[field[1]]
    if field not in holders or not suffix:
        return None
    if suffix[0] != ("INVOKEVIRTUAL", field[2][1:-1], "get", "()Ljava/lang/Object;"):
        return None
    if (suffix[1:] == [("CHECKCAST", ITEM)]
            or len(suffix) == 3 and suffix[1] == ("CHECKCAST", BLOCK) and suffix[2] in AS_ITEM):
        return holders[field]


def predicate(code, owner, holders, parents, methods):
    """Accept one tag or an OR of item tests, optionally gated by isTame()."""
    if len(code) < 5 or code[0] != ("INSTANCE",) or code[-1] != ("IRETURN",):
        return None
    ops = code[1:]  # Jump offsets count instructions, excluding the method header.
    yes, no = len(ops) - 4, len(ops) - 2
    branch = ops[yes:] == [("INT", "1"), ("GOTO", str(no + 1)), ("INT", "0"), ("IRETURN",)]
    end = yes if branch else len(ops) - 1
    body = ops[:end]
    # javac retains an unused Item local in some otherwise direct predicates.
    if len(body) >= 3 and body[0] == ("LOAD", "1") and body[1] in GET_ITEM and body[2] == ("STORE", "2"):
        body = body[3:]
    guards = [[("LOAD", "0"), ("INVOKEVIRTUAL", owner, name, "()Z"), ("IFEQ", str(no))]
              for name in ("isTame", "m_21824_")]
    tamed = False
    if branch and (body[:3] in guards or body[-3:] in guards):
        if not vanilla_tame(owner, parents, methods):
            return None
        tamed = True
        if body[:3] in guards:
            body = body[3:]
        else:
            # An earlier success jump would bypass a trailing tame check.
            body = body[:-3]
            if any(op[0] in ("IFNE", "IF_ACMPEQ") for op in body):
                return None
    rows, fields = [], []
    while body:
        if len(body) < 3 or body[0] != ("LOAD", "1"):
            return None
        equal = body[1] in GET_ITEM
        index = 2 if equal else 1
        if body[index][0] != "GETSTATIC":
            return None
        field = body[index][1:]
        fields.append(field)
        if equal:
            if not branch:
                return None
            test = next((i for i, op in enumerate(body) if op[0] in ("IF_ACMPEQ", "IF_ACMPNE")), -1)
            suffix = body[index+1:test]
        else:
            test = next((i for i, op in enumerate(body) if op in IS_ITEM or op in IS_TAG), -1)
            if test < 0:
                return None
            if body[test] in IS_TAG:
                if (not rows and test == 2 and field[2] == TAG
                        and body[3:] == ([("IFEQ", str(no))] if branch else [])):
                    return dict(fields=fields, tamed_only=tamed)
                return None
            suffix = body[index+1:test]
            test += 1
        if test < 0 or not (key := item(field, suffix, holders)) or key in rows:
            return None
        rows.append(key)
        body = body[test:]
        if branch:
            if body == [("IF_ACMPNE" if equal else "IFEQ", str(no))]:
                break
            if len(body) < 2 or body[0] != ("IF_ACMPEQ" if equal else "IFNE", str(yes)):
                return None
            body = body[1:]
        elif body:
            return None
    if rows:
        return dict(fields=fields, items=rows, tamed_only=tamed)


# The branch targets in --tables count bytecodes from zero, excluding STATIC/INSTANCE.
# Keep lookup semantics distinct: an original item literal is not a mutable item tag.
REPAIR_SIGNATURE = f"(L{STACK};L{STACK};)Z"
REPAIR_NAMES = {"m_6832_", "isValidRepairItem"}
# Fabric Yarn 1.20.1 build 10, Items / ItemTags. Unknown source fields stay unresolved.
FABRIC_FIELDS = {
    ("net/minecraft/class_1802", "field_8675", "Lnet/minecraft/class_1792;"): "minecraft:iron_nugget",
    ("net/minecraft/class_1802", "field_8276", "Lnet/minecraft/class_1792;"): "minecraft:string",
    ("net/minecraft/class_3489", "field_15537", "Lnet/minecraft/class_6862;"): "#minecraft:planks",
}
FABRIC_STACK = "net/minecraft/class_1799"
FABRIC_TEST = {
    False: ("INVOKEVIRTUAL", FABRIC_STACK, "method_31574", "(Lnet/minecraft/class_1792;)Z"),
    True: ("INVOKEVIRTUAL", FABRIC_STACK, "method_31573", "(Lnet/minecraft/class_6862;)Z"),
}


def material_field(field, suffix, holders, *, item_like=False):
    """Retain source type on all adopters: physical item, block as item, or live tag."""
    if not suffix:
        if result := FABRIC_FIELDS.get(field):
            return result
        if field == (ITEM + "s", "COPPER_INGOT", f"L{ITEM};"):
            return "minecraft:copper_ingot"
        if item_like and field in holders:
            return holders[field]
    return item(field, suffix, holders)


def item_repair_operand(code, name, holders):
    """Match the *second* argument of a complete isValidRepairItem, not a nearby get()."""
    if name not in REPAIR_NAMES or len(code) < 6 or code[:2] != [("INSTANCE",), ("LOAD", "2")] or code[2][0] != "GETSTATIC":
        return None
    end = next((i for i in range(3, len(code)) if code[i] in IS_ITEM), None)
    if end is None:
        return None
    result = material_field(code[2][1:], code[3:end], holders)
    if result is None:
        return None
    tail = code[end+1:]
    # Only Item's default (false) repair fallback may be discarded. A shield, e.g.,
    # checks planks in its superclass, and must not become a direct-only predicate.
    if tail == [("IRETURN",)] or tail == [
            ("IFNE", str(end + 6)), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
            ("INVOKESPECIAL", ITEM, name, REPAIR_SIGNATURE), ("IFEQ", str(end + 8)),
            ("INT", "1"), ("GOTO", str(end + 9)), ("INT", "0"), ("IRETURN",)]:
        return result
    return None


def released_held_pair(methods, owner, method, descriptor):
    """A two-material native interaction: gate the actual hand, then find AND consume the same secondary."""
    code = methods.get((owner, method, descriptor), [])
    keys = []
    for i, op in enumerate(code):
        if op not in FABRIC_TEST.values():
            continue
        if not i or code[i-1][0] != "GETSTATIC":
            raise ValueError("unknown stack selector in original repair method")
        key = material_field(code[i-1][1:], [], {})
        if not key or op != FABRIC_TEST[key.startswith("#")]:
            raise ValueError("unresolved literal item or live tag")
        keys.append((i-1, key))
    lambdas = [(i, op) for i, op in enumerate(code) if len(op) == 7 and op[:4] == (
        "LAMBDA", "test", "()Ljava/util/function/Predicate;", "STATIC")]
    if len(keys) != 2 or len(lambdas) != 1:
        raise ValueError("review independently gated hand and inventory selection")
    (a, held), (b, consumed) = keys
    i, callback = lambdas[0]
    hand_gets = {
        ("INVOKEVIRTUAL", "net/minecraft/class_1657", "method_6047", f"()L{FABRIC_STACK};"),
        ("INVOKEVIRTUAL", "net/minecraft/class_1657", "method_5998", f"(Lnet/minecraft/class_1268;)L{FABRIC_STACK};"),
    }
    held_get = a >= 1 and code[a-1] in hand_gets
    if a >= 3 and code[a-3] in hand_gets and code[a-2][0] == "STORE" and code[a-1] == ("LOAD", code[a-2][1]):
        held_get = True
    if (not 1 <= a < i < b or not held_get or code[a+2][0] not in ("IFEQ", "IFNE")
            or callback[4] != owner or callback[6] != f"(L{FABRIC_STACK};)Z"
            or code[i+1] != ("INVOKEVIRTUAL", "net/minecraft/class_1661", "method_43256", "(Ljava/util/function/Predicate;)Z")
            or code[i+2][0] not in ("IFEQ", "IFNE") or b+5 >= len(code) or code[b+2][0] != "IFEQ"
            or code[b-1][0] != "LOAD" or code[b+3:b+6] != [
                code[b-1], ("INT", "1"), ("INVOKEVIRTUAL", FABRIC_STACK, "method_7934", "(I)V")]):
        raise ValueError("review original hand, inventory and consumption branches")

    def rejects_false(jump):
        branch, target = code[jump]
        target = int(target) + 1
        reject = [("INT", "0"), ("IRETURN",)]
        return (branch == "IFEQ" and code[target:target+2] == reject
                or branch == "IFNE" and target == jump+3 and code[jump+1:target] == reject)

    shrink = ("INVOKEVIRTUAL", FABRIC_STACK, "method_7934", "(I)V")
    first = code[a-2:a] if code[a-1] in hand_gets else [code[a-1]]
    charge = [*first, ("INT", "1"), shrink]
    if (not rejects_false(a+2) or not rejects_false(i+2) or code.count(shrink) != 2
            or not any(code[j:j+len(charge)] == charge for j in range(i+3, b-len(charge)+1))):
        raise ValueError("review both actual payment branches")
    if methods.get(callback[4:], []) != [("STATIC",), ("LOAD", "0"), code[b], code[b+1], ("IRETURN",)]:
        raise ValueError("secondary item/tag for selection differs from consumed candidate")
    return held, consumed


def material_supplier(methods, symbols, owner, field):
    """Read the registered armor material's captured repair Ingredient, never the material's field name."""
    from port_tempt import INGREDIENT, INGREDIENT_TYPE, ITEM_LIKE
    from port_registrate import ENTRY, ITEM as REGISTER_ITEM, REGISTER
    holder = "Lnet/minecraft/core/Holder;"
    supplier = "Ljava/util/function/Supplier;"
    code = methods.get((owner, "<clinit>", "()V"), [])
    stores = [i for i, op in enumerate(code) if op == ("PUTSTATIC", owner, field, holder)]
    if len(stores) != 1 or stores[0] < 3:
        raise ValueError("ambiguous material holder")
    i = stores[0]
    maker, register = code[i-2:i]
    signature = f"(Ljava/lang/String;[II{holder}FF{supplier}){holder}"
    if (len(maker) != 7 or maker[:4] != ("LAMBDA", "get", "()"+supplier, "STATIC")
            or maker[4] != owner or maker[6] != "()"+INGREDIENT_TYPE
            or register != ("INVOKESTATIC", owner, "register", signature)):
        raise ValueError("unknown released material supplier")
    # Check the actual constructor reached by the registrar, not just a Supplier-typed argument.
    forward = methods.get(register[1:], [])
    extended = signature.replace(")","Ljava/util/List;)")
    if forward[-10:] != [*(("LOAD", str(n)) for n in range(8)),
                           ("INVOKESTATIC", owner, "register", extended), ("ARETURN",)]:
        raise ValueError("material helper changes argument order")
    real = methods.get((owner, "register", extended), [])
    ctor_type = "net/minecraft/world/item/ArmorMaterial"
    if len(real) < 12 or real[-10:-3] != [("LOAD", str(n)) for n in (8,2,3,6,7,4,5)]:
        raise ValueError("review repair supplier capture")
    fn = real[-3]
    if (len(fn) != 7 or fn[:2] != ("LAMBDA","get") or fn[3:5] != ("STATIC",owner)
            or real[-2][0:3] != ("INVOKEVIRTUAL","net/neoforged/neoforge/registries/DeferredRegister","register")
            or real[-1] != ("ARETURN",)):
        raise ValueError("review captured armor material")
    creation = methods.get(fn[4:], [])
    if creation != [("STATIC",), ("NEW", ctor_type), ("DUP",),
                    *(("LOAD", str(n)) for n in range(7)),
                    ("INVOKESPECIAL",ctor_type,"<init>",f"(Ljava/util/Map;I{holder}{supplier}Ljava/util/List;FF)V"),
                    ("ARETURN",)]:
        raise ValueError("review constructor's repair supplier")
    body = methods.get(maker[4:], [])
    if (len(body) != 9 or body[:5] != [("STATIC",), ("INT","1"), ("ARRAY", ITEM_LIKE), ("DUP",), ("INT","0")]
            or body[5][0] != "GETSTATIC" or body[6:] != [("AASTORE",),
                ("INVOKESTATIC", INGREDIENT, "of", f"([L{ITEM_LIKE};){INGREDIENT_TYPE}"), ("ARETURN",)]):
        raise ValueError("unknown released ingredient supplier")
    resource = body[5]
    if value := material_field(resource[1:], [], {}, item_like=True):
        return value
    if resource[3] != f"L{ENTRY};":
        raise ValueError("unknown ItemLike in released ingredient")
    original = symbols.get((resource[1], "<clinit>", "()V"), [])
    from port_items import initializers
    import port_registrate
    positions = [i for i,v in enumerate(original) if v == ("PUTSTATIC", *resource[1:])]
    if len(positions) != 1 or positions[0] < 5 or original[positions[0]-1] != REGISTER:
        raise ValueError("ambiguous ItemLike holder")
    end = positions[0]
    start = max((i+1 for i,v in enumerate(original[:end]) if v[0]=="PUTSTATIC"), default=0)
    part = original[start:end]
    if len(part)<5 or part[0][0]!="GETSTATIC" or part[1][0]!="STRING" or part[3]!=REGISTER_ITEM:
        raise ValueError("unknown registered ItemLike")
    ns = port_registrate.registered_namespace(symbols, part[0])
    roots = list(initializers(symbols))
    if (not ns or not any(n==ns and p==part[1][1] for n,p,_,_ in port_registrate.declarations(symbols, roots))):
        raise ValueError("unresolved registered ItemLike")
    return material_field(resource[1:], [], {resource[1:]: f"{ns}:{part[1][1]}"}, item_like=True)


def registered_item_repair(methods, goals, owner, path):
    from port_item_profiles import conditional_registration
    from port_tempt import aliases

    init = methods.get((owner, "<clinit>", "()V"), [])
    starts = [i for i, op in enumerate(init) if op == ("STRING", path)]
    if len(starts) != 1:
        raise ValueError("missing or ambiguous item declaration")
    i = starts[0]
    if len(init) - i < 4 or conditional_registration(init, i, i + 3):
        raise ValueError("incomplete or conditional item declaration")
    supplier, register, holder = init[i + 1:i + 4]
    goals.get((owner, "<clinit>", "()V"))  # populate the lazy registry/alias view
    if (len(supplier) != 7 or supplier[:4] != ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC")
            or supplier[4] != owner or holder[0] != "PUTSTATIC"
            or register[:3] != ("INVOKEVIRTUAL", "net/minecraftforge/registries/DeferredRegister", "register")
            or aliases(goals).get(holder[1:], "").partition(":")[2] != path):
        raise ValueError("unresolved item binding")
    factory = methods.get(supplier[4:], [])
    if (len(factory) < 5 or factory[:1] != [("STATIC",)] or factory[1][0] != "NEW" or factory[2] != ("DUP",)
            or factory[-2][:3] != ("INVOKESPECIAL", factory[1][1], "<init>") or factory[-1] != ("ARETURN",)
            or any(op[0].startswith(("IF", "GOTO")) or op[0] in ("ATHROW", "TABLESWITCH", "LOOKUPSWITCH")
                   for op in factory)):
        raise ValueError("ambiguous registered tool class")
    impl = factory[1][1]
    methods.get((impl, "<clinit>", "()V"))  # load the actual constructed type
    matches = [(key, code) for key, code in methods.items()
               if key[0] == impl and key[1] in REPAIR_NAMES and key[2] == REPAIR_SIGNATURE]
    if len(matches) != 1:
        raise ValueError("unknown released item repair")
    k, code = matches[0]
    for op in code:
        if op[0] == "GETSTATIC" and op[3] == "Lnet/minecraftforge/registries/RegistryObject;":
            goals.get((op[1], "<clinit>", "()V"))
    return item_repair_operand(code, k[1], aliases(goals))


def release_repair_module(jar, policy):
    """Emit reviewed source selections; Rust still owns item use, pairing and payment."""
    import re
    import zipfile
    from port_jar import Release
    from port_registrate import release_methods
    if (not isinstance(policy, dict) or policy.keys() != {"sha256", "sources"}
            or not isinstance(policy["sources"], list) or not 0 < len(policy["sources"]) <= 64):
        raise ValueError("expected reviewed material source list")
    release = Release(jar, normalize=False)
    if release.sha256 != policy["sha256"]:
        raise ValueError("material selection requires the exact gameplay release")
    out = {}
    common = {"kind", "symbol", "owner"}
    with zipfile.ZipFile(jar) as archive:
        methods = release_methods(release, archive)
        goals = release_methods(release, archive, "--goals")
        symbols = release_methods(release, archive, None)
        for source in policy["sources"]:
            if (not isinstance(source, dict) or not common <= source.keys()
                    or not all(isinstance(v, str) and v for v in source.values())):
                raise ValueError("invalid material source")
            kind, name, owner = (source[k] for k in ("kind", "symbol", "owner"))
            if not re.fullmatch("[A-Z][A-Z_0-9]*", name) or not re.fullmatch("[A-Za-z0-9_$/]+", owner):
                raise ValueError("invalid binding")
            if kind == "item" and source.keys() == common | {"item"}:
                rows = [(name, registered_item_repair(methods, goals, owner, source["item"]))]
            elif kind == "armor" and source.keys() == common | {"field"}:
                rows = [(name, material_supplier(methods, symbols, owner, source["field"]))]
            elif kind == "held_pair" and source.keys() == common | {"method", "descriptor"}:
                hand, supply = released_held_pair(methods, owner, source["method"], source["descriptor"])
                rows = [(name + "_HAND", hand), (name + "_SUPPLY", supply)]
            else:
                raise ValueError("unknown material source")
            for symbol, value in rows:
                if (symbol in out or not isinstance(value, str)
                        or not re.fullmatch(r"#?[a-z0-9_.-]+:[a-z0-9_./-]+", value)):
                    raise ValueError("unresolved released material: " + symbol)
                out[symbol] = value
    return ("// Generated from the original repair item and tag selectors.\n\n" +
            "".join(f'pub(crate) const {k}: &str = "{v}";\n' for k,v in sorted(out.items()))).encode()
