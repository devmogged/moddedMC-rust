"""Conservative IDs of literal noncapturing factories on typed registries."""

import re
from collections import defaultdict

from port_arch_factories import final_fields
from port_factory_variants import REFERENCE, STRING, SUPPLIER, holders
from port_jar import identifier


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


def registrations(methods, sites, rows, root, factory_desc):
    """Each literal ID feeds a final registry entry; runtime binding is a separate question."""
    by_caller = defaultdict(dict)
    for row in rows:
        factory, caller, register = row["factory"], row["caller"], row["register"]
        if (factory[2] == factory_desc and factory[0] == caller[0] and row["opcode"] == "INVOKEINTERFACE"
                and register[1] == "register" and re.fullmatch(rf"\({STRING}{SUPPLIER}\){REFERENCE}", register[2])):
            by_caller[caller][row["path"], factory, register] = row

    for caller, known in by_caller.items():
        body, fields = sealed_initializer(methods, sites, caller)
        roots = {registry: (start, ns) for start, registry, ns in holders(body, fields, root)}
        if not roots:
            continue
        for i in range(1, len(body) - 4):
            get, key, handle, call, put = body[i:i + 5]
            if (get[0] != "GETSTATIC" or get[1:] not in roots or key[0] != "STRING"
                    or not all(identifier(part) for part in key[1].split("/"))
                    or handle[:4] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC")
                    or call[:2] != ("INVOKEINTERFACE", get[3][1:-1]) or put[0] != "PUTSTATIC"
                    or put[1:] not in fields or put[3] != call[3].rpartition(")")[2]):
                continue
            start, ns = roots[get[1:]]
            if i > start and (row := known.get((key[1], handle[4:], call[1:]))):
                yield row, i + 1, f"{ns}:{key[1]}", put[1:]
