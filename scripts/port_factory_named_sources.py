"""Conservative IDs of literal noncapturing factories on typed registries."""

import re
from collections import defaultdict

from port_arch_factories import final_fields
from port_factory_variants import REFERENCE, STRING, SUPPLIER, holders
from port_jar import identifier
from port_wrappers import NEO

REGISTRY = "Lnet/minecraft/core/Registry;"
DEFERRED = f"L{NEO};"
HOLDER = f"L{NEO.rsplit('/', 1)[0]}/DeferredHolder;"
REGISTER = (NEO, "register", f"({STRING}{SUPPLIER}){HOLDER}")


def deferred_holders(code, fields, builtin):
    """A direct NeoForge DeferredRegister of one given builtin registry."""
    create = ("INVOKESTATIC", NEO, "create", f"({REGISTRY}{STRING}){DEFERRED}")
    for i in range(1, len(code) - 3):
        registry, name, invocation, target = code[i:i + 4]
        if (registry == builtin and name[0] == "STRING" and name[1] != "minecraft" and identifier(name[1])
                and invocation == create and target[0] == "PUTSTATIC" and target[3] == DEFERRED
                and target[1:] in fields):
            yield i + 3, target[1:], name[1]


def sealed_initializer(methods, sites, key):
    """Reify known class literals, keeping every other opaque instruction opaque."""
    code = list(methods.get(key, ()))
    for site in sites.get(key, ()):
        if len(site) == 3 and site[0] == "LITERAL" and re.fullmatch(REFERENCE, site[2]):
            i = 1 + int(site[1])
            if 1 <= i < len(code) and code[i] == ("?",):
                code[i] = ("CLASS", site[2])
    marker = key[0], "<fields>", "-"
    fields = set() if any(op[0].startswith(("JSR", "RET")) for op in code[1:-1]) else final_fields(
        {key: code, marker: methods.get(marker, ())}, key)
    return code, fields


def registration_method(method, deferred):
    if deferred:
        return method == REGISTER
    return method[1] == "register" and re.fullmatch(rf"\({STRING}{SUPPLIER}\){REFERENCE}", method[2])


def literal_registration_sites(methods, sites, root, *, deferred=False):
    """Count direct literal calls on observed typed roots, independent of the holder."""
    opcode = "INVOKEVIRTUAL" if deferred else "INVOKEINTERFACE"
    root_reader = deferred_holders if deferred else holders
    for caller in methods:
        if caller[1:] != ("<clinit>", "()V"):
            continue
        body, fields = sealed_initializer(methods, sites, caller)
        roots = {registry: (start, ns) for start, registry, ns in root_reader(body, fields, root)}
        if not roots:
            continue
        for i in range(1, len(body) - 3):
            read, key, supplier, call = body[i:i + 4]
            if (read[0] != "GETSTATIC" or read[1:] not in roots or key[0] != "STRING"
                    or not all(identifier(part) for part in key[1].split("/"))
                    or len(call) != 4 or call[:2] != (opcode, read[3][1:-1])
                    or not registration_method(call[1:], deferred)):
                continue
            # A reference may be opaque, but it must still occupy exactly the
            # supplier operand. Do not count unrelated lookups or guess through
            # computed keys or multi-instruction argument construction.
            if (supplier != ("ACONST_NULL",)
                    and not (supplier[0] == "GETSTATIC" and supplier[3] == SUPPLIER)
                    and supplier[:3] != ("LAMBDA", "get", "()" + SUPPLIER)):
                continue
            start, ns = roots[read[1:]]
            if i > start:
                yield caller, i + 1, f"{ns}:{key[1]}"


def registrations(methods, sites, rows, root, factory_desc, *, deferred=False):
    """Each literal ID feeds a final registry entry; runtime binding is a separate question."""
    by_caller = defaultdict(dict)
    opcode = "INVOKEVIRTUAL" if deferred else "INVOKEINTERFACE"
    root_reader = deferred_holders if deferred else holders
    for row in rows:
        factory, caller, register = row["factory"], row["caller"], row["register"]
        can_register = registration_method(register, deferred)
        if factory[2] == factory_desc and factory[0] == caller[0] and row["opcode"] == opcode and can_register:
            by_caller[caller][row["path"], factory, register] = row

    for caller, known in by_caller.items():
        body, fields = sealed_initializer(methods, sites, caller)
        roots = {registry: (start, ns) for start, registry, ns in root_reader(body, fields, root)}
        if not roots:
            continue
        for i in range(1, len(body) - 4):
            get, key, handle, call, put = body[i:i + 5]
            if len(call) != 4:
                continue
            output = (HOLDER, SUPPLIER) if deferred else (call[3].rpartition(")")[2],)
            if (get[0] != "GETSTATIC" or get[1:] not in roots or key[0] != "STRING"
                    or not all(identifier(part) for part in key[1].split("/"))
                    or handle[:4] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC")
                    or call[:2] != (opcode, get[3][1:-1]) or put[0] != "PUTSTATIC"
                    or put[1:] not in fields or put[3] not in output):
                continue
            start, ns = roots[get[1:]]
            if i > start and (row := known.get((key[1], handle[4:], call[1:]))):
                yield row, i + 1, f"{ns}:{key[1]}", put[1:]
