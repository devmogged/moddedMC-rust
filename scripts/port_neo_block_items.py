"""Trace a typed NeoForge DeferredBlock input to a literal DeferredItem registration."""

from collections import Counter

from port_arch_factories import BLOCK, ITEM_TYPES, PROPS, STRING, SUPPLIER, final_fields, join_declarations
from port_classfile import builder_call, constructor
from port_items import NEO
from port_jar import identifier


def types(kind):
    name = kind.title()
    registry = f"{NEO}${name}s"
    holder = f"{NEO.rpartition('/')[0]}/Deferred{name}"
    return registry, holder


def registry_roots(methods):
    roots = {}
    for caller, code in methods.items():
        if caller[1:] != ("<clinit>", "()V"):
            continue
        sealed = final_fields(methods, caller)
        if not sealed or any(op[0].endswith("RETURN") or op[0] in {"JSR", "JSR_W", "RET"} for op in code[1:-1]):
            continue
        for kind in ("block", "item"):
            registry, holder = types(kind)
            create = ("INVOKESTATIC", NEO, "create" + kind.title() + "s", f"({STRING})L{registry};")
            register = ("INVOKEVIRTUAL", registry, "register", f"({STRING}{SUPPLIER})L{holder};")
            for i in range(1, len(code) - 2):
                ns, call, target = code[i:i+3]
                if (ns[0] == "STRING" and ns[1] != "minecraft" and identifier(ns[1]) and call == create
                        and target[0] == "PUTSTATIC" and target[3] == f"L{registry};" and target[1:] in sealed):
                    roots[target[1:]] = (caller, i + 2, kind, ns[1], holder, register, sealed)
    return roots


def declarations(rows, methods):
    roots = registry_roots(methods)
    if not roots:
        return
    known = {(r["caller"], r["path"], r["factory"], r["register"]): r for r in rows
             if r.get("shape") == "supplier" and not r.get("review") and r["opcode"] == "INVOKEVIRTUAL"}
    declarations, ids = [], Counter()
    for caller, code in methods.items():
        # A discarded handle or an opaque supplier is still a competing registration.
        # Count possible literal sites, including in other classes/guarded methods.
        # If an intervening instruction is ambiguous, prefer refusing a link.
        calls = {op for op in code if op[0] == "INVOKEVIRTUAL" and op[2] == "register"}
        if not calls:
            continue
        for i, (get, key) in enumerate(zip(code, code[1:])):
            if get[0] != "GETSTATIC" or get[1:] not in roots or key[0] != "STRING":
                continue
            origin, write, kind, ns, holder, register, sealed = roots[get[1:]]
            if register not in calls or not all(identifier(part) for part in key[1].split("/")):
                continue
            id_ = ns + ":" + key[1]
            ids[kind, id_] += 1
            if caller != origin or i <= write or i + 4 >= len(code):
                continue
            handle, call, put = code[i+2:i+5]
            if (handle[:4] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC") or call != register
                    or put[0] != "PUTSTATIC" or put[3] != f"L{holder};" or put[1:] not in sealed):
                continue
            if row := known.get((caller, key[1], handle[4:], register[1:])):
                declarations.append((row, (kind, id_, put[1:], get[1:])))
    for row, entry in declarations:
        if ids[entry[:2]] == 1:
            yield row, entry


def property_source(code):
    """Describe a properties argument without interpreting a helper or generating settings."""
    if code[:3] == constructor(PROPS):
        details, pending = dict(property_input="new"), code[3:]
    elif code and code[0][0] == "INVOKESTATIC" and code[0][3] == f"()L{PROPS};":
        # The helper takes no arguments, so it cannot replace the block operand below it.
        details, pending = dict(property_factory=code[0][1:]), code[1:]
    else:
        return
    updates = pending
    while pending:
        if builder_call(pending[0], PROPS, {"fireResistant"}):
            pending = pending[1:]
        elif (len(pending) >= 2 and pending[0][0] == "INT" and 1 <= int(pending[0][1]) <= 99
                and builder_call(pending[1], PROPS, {"stacksTo"}, "I")):
            pending = pending[2:]
        else:
            return
    if updates:
        details["property_calls"] = updates
    return details


def item_input(row, methods):
    item = row["constructor"]
    if item not in ITEM_TYPES:
        return
    _, holder = types("block")
    code = methods.get(row["factory"], ())
    if (not 9 <= len(code) <= 19 or code[:3] != [("STATIC",), ("NEW", item), ("DUP",)]
            or code[3][0] != "GETSTATIC" or code[3][3] != f"L{holder};"
            or code[4:6] != [("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"), ("CHECKCAST", BLOCK)]
            or code[-2:] != [("INVOKESPECIAL", item, "<init>", f"(L{BLOCK};L{PROPS};)V"), ("ARETURN",)]):
        return
    if details := property_source(code[6:-2]):
        return code[3][1:], details


def links(rows, methods, hashes):
    return join_declarations(list(declarations(rows, methods)), methods, hashes, item_input)
