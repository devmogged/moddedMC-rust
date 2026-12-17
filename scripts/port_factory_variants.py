"""Review-only paths from literal arguments forwarded into a registry supplier."""

import re
from collections import Counter
from typing import NamedTuple

from port_items import method_groups
from port_jar import identifier

STRING = "Ljava/lang/String;"
LOCATION = "Lnet/minecraft/resources/ResourceLocation;"
SUPPLIER = "Ljava/util/function/Supplier;"
BLOCK_PROPERTIES = "net/minecraft/world/level/block/state/BlockBehaviour$Properties"
LIST = "Ljava/util/List;"
BLOCK = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "BLOCK",
         "Lnet/minecraft/core/DefaultedRegistry;")
REFERENCE = r"L[\w$/]+;"
INITIALIZER = {"GETSTATIC", "PUTSTATIC", "INVOKESTATIC", "INVOKEINTERFACE", "INVOKESPECIAL",
               "ACONST_NULL", "STRING", "INT", "NEW", "DUP", "LAMBDA"}


class Input(NamedTuple):
    kind: str
    value: object
    origin: object = None  # Only stable parameter/side-call sites may become captures.


def holders(code, fields, builtin=BLOCK):
    """Only final local fields created from a builtin registry and a literal namespace."""
    for i, entry in enumerate(code):
        if entry != builtin or i == 0 or i + 3 >= len(code):
            continue
        service = code[i - 1]
        name, call, target = code[i + 1:i + 4]
        if (service[0] == "GETSTATIC" and re.fullmatch(REFERENCE, service[3])
                and name[0] == "STRING" and identifier(name[1]) and name[1] != "minecraft"
                and target[0] == "PUTSTATIC" and target[1:] in fields and re.fullmatch(REFERENCE, target[3])
                and call == ("INVOKEINTERFACE", service[3][1:-1], "create",
                             f"(Lnet/minecraft/core/Registry;{STRING}){target[3]}")):
            yield i + 3, target[1:], name[1]


def literal_lists(code, fields):
    """A side-list append is evidence, not evidence of what its consumers do."""
    init = [("NEW", "java/util/ArrayList"), ("DUP",), ("INVOKESPECIAL", "java/util/ArrayList", "<init>", "()V")]
    return {put[1:]: i for i, put in enumerate(code)
            if i >= len(init) and put[0] == "PUTSTATIC" and put[3] == LIST and put[1:] in fields
            and code[i - len(init):i] == init}


def arguments(methods, code, i, owner, namespace, result):
    """Read contiguous key + integer/boolean literals. Never derive an ID from a field name."""
    match = re.fullmatch(rf"\(({STRING}|{LOCATION})([IZ]{{0,4}})\){re.escape(result)}", code[i][3])
    if not match:
        return
    first, params = match.groups()
    start = i - len(params)
    if start < 1 + (first == LOCATION):
        return
    key = code[start - 1]
    if first == LOCATION:
        if (key[:2] != ("INVOKESTATIC", owner) or key[3] != f"({STRING}){LOCATION}"
                or methods.get(key[1:]) != [
                    ("STATIC",), ("STRING", namespace), ("LOAD", "0"),
                    ("INVOKESTATIC", LOCATION[1:-1], "fromNamespaceAndPath", f"({STRING}{STRING}){LOCATION}"),
                    ("ARETURN",)]):
            return
        key = code[start - 2]
    if key[0] != "STRING" or not all(identifier(part) for part in key[1].split("/")):
        return
    args = [Input(first, key[1], dict(argument=0))]
    for kind, op in zip(params, code[start:i]):
        if op[0] != "INT" or kind == "Z" and op[1] not in ("0", "1"):
            return
        args.append(Input(kind, int(op[1]) if kind == "I" else op[1] == "1", dict(argument=len(args))))
    return args


def allocation(methods, factory, captures):
    """Identify a NEW/initializer site, not what a later call or cast actually returns."""
    code = methods.get(factory, ())
    if (not 5 <= len(code) <= 24 or code[0] != ("STATIC",) or code[1][0] != "NEW"
            or code[2] != ("DUP",) or code[-1] != ("ARETURN",)):
        return
    cls = code[1][1]
    expected = factory[2].partition(")")[2]
    if not re.fullmatch(REFERENCE, expected) or any("?" in op for op in code):
        return
    reads = {("LOAD", str(i)): v.kind for i, v in enumerate(captures)}
    ops, row = code[3:-1], dict(type=cls)
    if len(ops) >= 4 and ops[-1] == ("CHECKCAST", cls) and ops[-2][:2] == ("INVOKEVIRTUAL", cls):
        row["cast"] = cls
        ops = ops[:-1]
    if len(ops) >= 3 and ops[-1][:2] == ("INVOKEVIRTUAL", cls):
        arg, then = ops[-2:]
        if arg[0] == "STRING":
            row["argument"] = arg[1]
            kind = STRING
        elif arg in reads:
            row["argument"] = dict(capture=int(arg[1]))
            kind = reads[arg]
        else:
            return
        result = REFERENCE if "cast" in row else re.escape(f"L{cls};")
        if not re.fullmatch(rf"\({re.escape(kind)}\){result}", then[3]):
            return
        row["then"] = then[1:]
        ops = ops[:-2]
    if expected != f"L{cls};":
        if "then" in row:
            return
        row["declared_return"] = expected[1:-1]
    types, calls = [], []
    for op in ops[:-1]:
        if op in reads:
            types.append(reads[op])
        elif (op == ("INVOKESTATIC", BLOCK_PROPERTIES, "of", f"()L{BLOCK_PROPERTIES};")
              or op[:2] == ("INVOKESTATIC", factory[0]) and re.fullmatch(rf"\(\){REFERENCE}", op[3])):
            types.append(op[3][2:])
            calls.append(op[1:])
        elif (op[0] == "INVOKEVIRTUAL" and types and types[-1] == f"L{op[1]};" and op[3] == "()" + types[-1]):
            calls.append(op[1:])
        else:
            return
    if ops[-1] == ("INVOKESPECIAL", cls, "<init>", f"({''.join(types)})V"):
        return dict(row, descriptor=ops[-1][3], calls=calls)


def path_inputs(ops, sites, params, registry, start=0):
    """Bounded straight-line helper prefix. A side input is a call site, never an evaluated config."""
    stack = []
    slots = {str(i): v for i, v in enumerate(params)}
    i = start
    while i < len(ops):
        op = ops[i]
        if "?" in op[1:]:
            return
        if op[0] == "LOAD" and op[1] in slots:
            stack.append(slots[op[1]])
        elif op[0] == "STORE" and op[1] not in slots and stack:
            slots[op[1]] = stack.pop()
        elif op == ("GETSTATIC", *registry):
            stack.append(Input(registry[2], registry))
        elif op == ("INVOKEVIRTUAL", LOCATION[1:-1], "getPath", f"(){STRING}") and stack and stack[-1].kind == LOCATION:
            stack[-1] = Input(STRING, stack[-1].value)
        elif op[0] in ("IFEQ", "IFNE") and stack and stack[-1].kind == "Z" and i + 3 < len(ops):
            left, jump, right = ops[i + 1:i + 4]
            if not (op[1] == str(i + 3) and jump == ("GOTO", str(i + 4)) and left[0] == right[0] == "STRING"):
                return
            value = stack.pop().value
            stack.append(Input(STRING, (left if value == (op[0] == "IFEQ") else right)[1]))
            i += 3
        elif op[0] in ("?", "CONCAT") and ("JOIN", str(i)) in sites:
            desc, pattern = sites["JOIN", str(i)]
            count = pattern.count("$")
            terms = stack[-count:]
            if (not 1 <= count <= 5 or len(terms) != count or not all(v.kind in (STRING, "I") for v in terms)
                    or desc != "(" + "".join(v.kind for v in terms) + ")" + STRING):
                return
            parts = pattern.split("$")
            name = parts[0] + "".join(str(v.value) + suffix for v, suffix in zip(terms, parts[1:]))
            if len(name) > 256:
                return
            stack[-count:] = [Input(STRING, name)]
        elif op[:2] == ("INVOKESTATIC", registry[0]):
            call = re.fullmatch(rf"\(([IZ]{{1,4}})\)({REFERENCE})", op[3])
            if not call or call[2] in (STRING, LOCATION, registry[2]):
                return
            count = len(call[1])
            if "".join(v.kind for v in stack[-count:]) != call[1]:
                return
            origin = dict(call=op[1:], inputs=[v.origin for v in stack[-count:]])
            stack[-count:] = [Input(call[2], None, origin)]
        else:
            return
        i += 1
    return stack


def trace(methods, index, registry, method, args, result, lists, caller_pc):
    """Follow at most one same-owner forwarding overload, then an exact Supplier.get."""
    owner, _, desc = method
    code = methods.get(method, ())
    forward = [("STATIC",), ("GETSTATIC", *registry), *(("LOAD", str(i)) for i in range(len(args)))]
    params = args
    if (len(code) == len(forward) + 2 and code[:-2] == forward and code[-1] == ("ARETURN",)
            and code[-2][:2] == ("INVOKESTATIC", owner) and code[-2][3] == "(" + registry[2] + desc[1:]):
        method = code[-2][1:]
        code = methods.get(method, ())
        params = [Input(registry[2], registry), *args]
    if (not 6 <= len(code) <= 40 or code[0] != ("STATIC",) or code[-1] != ("ARETURN",)
            or code[-2] != ("INVOKEINTERFACE", registry[2][1:-1], "register", f"({STRING}{SUPPLIER}){result}")
            or code[-3][:2] != ("LAMBDA", "get")):
        return
    start, append = 0, None
    if (params[0].kind == STRING and code[1][0] == "GETSTATIC" and lists.get(code[1][1:], caller_pc) < caller_pc
            and code[2:5] == [("LOAD", "0"), ("INVOKEINTERFACE", "java/util/List", "add", "(Ljava/lang/Object;)Z"),
                              ("POP",)]):
        start, append = 4, code[1][1:]
    sites = {op[:2]: op[2:] for op in index.get(method, ())}
    stack = path_inputs(code[1:-3], sites, params, registry, start)
    if (not stack or len(stack) < 2 or stack[0] != Input(registry[2], registry) or stack[1].kind != STRING
            or not all(identifier(part) for part in stack[1].value.split("/"))):
        return
    captures = stack[2:]
    if any(v.origin is None for v in captures):
        return
    signature = "(" + "".join(v.kind for v in captures) + ")"
    factory = code[-3][4:]
    target = sites.get(("GET", str(len(code) - 4)))
    if (not target or not re.fullmatch(rf"\(\){REFERENCE}", target[0])
            or code[-3][2] != signature + SUPPLIER):
        return
    if (code[-3][3] == "CONSTRUCTOR" and not captures and factory[1:] == ("<init>", "()V")):
        site = dict(type=factory[0], descriptor="()V", calls=[])
        if target[0] != f"()L{factory[0]};":
            site["declared_return"] = target[0][3:-1]
    elif code[-3][3:5] == ("STATIC", owner) and factory[2] == signature + target[0][2:]:
        site = allocation(methods, factory, captures)
    else:
        return
    if site:
        row = dict(helper=method, register=code[-2][1:], factory=factory,
                   captures=[v.origin for v in captures], allocation=site,
                   review="check captured inputs, registry service and any post-construction call")
        if append:
            row["side_list_append"] = dict(field=append, argument=0)
        return stack[1].value, row


def variant_families(reader, methods, hashes):
    """Set aside review-only evidence; existing named bindings and direct factory counts cannot consume it."""
    index = None
    families, counts = {}, Counter()
    for (owner, name, desc), code in sorted(methods.items()):
        if (name != "<clinit>" or desc != "()V" or BLOCK not in code or code[0] != ("STATIC",)
                or code[-1] != ("RETURN",) or any("?" in op or op[0] not in INITIALIZER for op in code[1:-1])):
            continue
        source = hashes.get(("class", owner + ".class"))
        if not source:
            continue
        writes = Counter(op[1:] for op in code if op[0] == "PUTSTATIC")
        fields = {(owner, *x[1:]) for x in methods.get((owner, "<fields>", "-"), ())
                  if x[0] == "STATIC" and writes[(owner, *x[1:])] == 1}
        lists = literal_lists(code, fields)
        registries = list(holders(code, fields))
        if len(registries) > 4:  # Bound repeated scans of large initializer tables.
            continue
        for start, registry, namespace in registries:
            if index is None:
                index = next(method_groups([reader], "--factory-variants"))
            for i in range(start + 1, len(code) - 1):
                field = code[i + 1]
                if (code[i][:2] != ("INVOKESTATIC", owner) or field[0] != "PUTSTATIC"
                        or field[1:] not in fields or not re.fullmatch(REFERENCE, field[3])):
                    continue
                args = arguments(methods, code, i, owner, namespace, field[3])
                if not args:
                    continue
                wrapper = code[i][1:]
                result = trace(methods, index, registry, wrapper, args, field[3], lists, i)
                if not result:
                    continue
                path, site = result
                asset = hashes.get(("assets", f"assets/{namespace}/blockstates/{path}.json"))
                if not asset:
                    continue
                # One exact method body per registry/overload. Keep long JVM descriptors
                # and fixed capture origins once, not once per call in the table.
                family = families.setdefault((registry, wrapper), dict(
                    site, wrapper=wrapper, registry=registry, factory_source=source, variants=[]))
                key = f"{namespace}:{path}"
                counts[key] += 1
                family["variants"].append(dict(id=key, field=field[2], arguments=[v.value for v in args],
                                               asset_sha256=asset))
    for family in families.values():
        family["variants"] = [r for r in family["variants"] if counts[r["id"]] == 1]
    return [family for family in families.values() if family["variants"]]
