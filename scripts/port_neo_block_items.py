"""Trace a typed NeoForge DeferredBlock input to a literal DeferredItem registration."""

from collections import Counter, defaultdict

from port_arch_factories import BLOCK, ITEM_TYPES, PROPS, STRING, SUPPLIER, final_fields, join_declarations
from port_classfile import constructor
from port_items import NEO
from port_jar import identifier


def types(kind):
    name = kind.title()
    registry = f"{NEO}${name}s"
    holder = f"{NEO.rpartition('/')[0]}/Deferred{name}"
    return registry, holder


def declarations(rows, methods):
    by_caller = defaultdict(dict)
    for row in rows:
        if row.get("shape") == "supplier" and not row.get("review") and row["opcode"] == "INVOKEVIRTUAL":
            by_caller[row["caller"]][row["path"], row["factory"], row["register"]] = row
    declarations = []
    ids = Counter()
    for caller, candidates in by_caller.items():
        sealed = final_fields(methods, caller)
        code = methods[caller]
        if not sealed or any(op[0].endswith("RETURN") or op[0] in {"JSR", "JSR_W", "RET"} for op in code[1:-1]):
            continue
        for kind in ("block", "item"):
            registry, holder = types(kind)
            creation = ("INVOKESTATIC", NEO, "create" + kind.title() + "s", f"({STRING})L{registry};")
            register = ("INVOKEVIRTUAL", registry, "register", f"({STRING}{SUPPLIER})L{holder};")
            roots = {}
            for i in range(1, len(code) - 2):
                op, call, target = code[i:i+3]
                if (op[0] == "STRING" and op[1] != "minecraft" and identifier(op[1]) and call == creation
                        and target[0] == "PUTSTATIC" and target[3] == f"L{registry};" and target[1:] in sealed):
                    roots[target[1:]] = op[1]
                if i + 4 >= len(code) or op[0] != "GETSTATIC" or op[1:] not in roots:
                    continue
                key, handle, call, put = code[i+1:i+5]
                if (key[0] != "STRING" or not all(identifier(p) for p in key[1].split("/"))
                        or handle[:3] != ("LAMBDA", "get", "()" + SUPPLIER) or call != register
                        or put[0] != "PUTSTATIC" or put[3] != f"L{holder};" or put[1:] not in sealed):
                    continue
                key_id = roots[op[1:]] + ":" + key[1]
                ids[kind, key_id] += 1
                row = candidates.get((key[1], handle[4:], register[1:]))
                if row and handle[3] == "STATIC":
                    declarations.append((row, (kind, key_id, put[1:], op[1:])))
    # Even a review-only supplier can make a second declaration of the same name ambiguous.
    for row, entry in declarations:
        if ids[entry[:2]] == 1:
            yield row, entry


def item_input(row, methods):
    item = row["constructor"]
    if item not in ITEM_TYPES:
        return
    _, holder = types("block")
    code = methods.get(row["factory"], ())
    if (len(code) not in (9, 11) or code[:3] != [("STATIC",), ("NEW", item), ("DUP",)]
            or code[3][0] != "GETSTATIC" or code[3][3] != f"L{holder};"
            or code[4:6] != [("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"), ("CHECKCAST", BLOCK)]
            or code[-2:] != [("INVOKESPECIAL", item, "<init>", f"(L{BLOCK};L{PROPS};)V"), ("ARETURN",)]):
        return
    props = code[6:-2]
    if props == constructor(PROPS):
        return code[3][1:], dict(property_input="new")
    if len(props) == 1 and props[0][0] == "INVOKESTATIC" and props[0][3] == f"()L{PROPS};":
        # The helper takes no stack arguments; it cannot replace the block operand beneath its result.
        # Its contents and runtime effects are unknown, especially when the helper is in a dependency.
        return code[3][1:], dict(property_factory=props[0][1:])


def links(rows, methods, hashes):
    return join_declarations(list(declarations(rows, methods)), methods, hashes, item_input)
