"""Exact, closed static Forge-family builder sequences. Never run an initializer."""

import re

from port_items import method_groups

SPECS = ("net/neoforged/neoforge/common/ModConfigSpec", "net/minecraftforge/common/ForgeConfigSpec")
STRING = "Ljava/lang/String;"

ID = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")


def trace(code, owner, spec, fields, writes, define):
    """Prove the complete builder, its section stack and each scalar destination."""
    builder = spec + "$Builder"
    builder_kind = f"L{builder};"
    root_kind = f"L{spec};"
    scalar_kinds = (f"L{spec}$BooleanValue;", f"L{spec}$IntValue;", f"L{spec}$DoubleValue;")
    names = {name: kind for name, kind in fields if kind in (*scalar_kinds, builder_kind, root_kind)}
    if len(names) != len(fields) or not 3 <= len(names) <= 258:
        raise ValueError("expected unique, bounded static settings fields")
    for name, kind in names.items():
        if not ID.fullmatch(name) or writes[name, kind] != 1:
            raise ValueError(f"{name}: expected a single unambiguous writer")
    roots = [name for name, kind in fields if kind == builder_kind]
    specs = [name for name, kind in fields if kind == root_kind]
    if len(roots) != 1 or len(specs) != 1:
        raise ValueError("expected one final builder and one final spec")
    receiver = ("GETSTATIC", owner, roots[0], builder_kind)
    if (code[:5] != [("STATIC",), ("NEW", builder), ("DUP",), ("INVOKESPECIAL", builder, "<init>", "()V"),
                     ("PUTSTATIC", owner, roots[0], builder_kind)]
            or code[-4:] != [receiver, ("INVOKEVIRTUAL", builder, "build", f"(){root_kind}"),
                             ("PUTSTATIC", owner, specs[0], root_kind), ("RETURN",)]):
        raise ValueError("expected a direct builder constructor and final build")
    push = ("INVOKEVIRTUAL", builder, "push", f"({STRING}){builder_kind}")
    pop = ("INVOKEVIRTUAL", builder, "pop", f"(){builder_kind}")
    comment = ("INVOKEVIRTUAL", builder, "comment", f"({STRING}){builder_kind}")
    path, sections, seen, result = [], set(), set(), {}
    start = 5
    for i in range(start, len(code) - 4):
        op = code[i]
        if op[0] not in ("PUTSTATIC", "POP"):
            continue
        step = code[start:i + 1]
        start = i + 1
        if (len(step) >= 4 and step[0] == receiver and step[-1] == ("POP",)
                and len(step) % 2 == 0
                and all(step[n][0] in ("STRING", "TEXT") and step[n+1] == comment
                        for n in range(1, len(step)-1, 2))):
            continue
        if (len(step) >= 4 and step[0] == receiver and step[-3][0] == "STRING"
                and step[-2:] == [push, ("POP",)] and (len(step) - 4) % 2 == 0
                and all(step[n][0] in ("STRING", "TEXT") and step[n+1] == comment
                        for n in range(1, len(step)-3, 2))):
            if len(path) >= 16:
                raise ValueError("overly deep settings sections")
            label = " ".join(step[-3][1:])
            if not re.fullmatch("[A-Za-z0-9_ -]+", label) or (*path, label) in seen:
                raise ValueError("ambiguous or conflicting section path")
            path.append(label)
            sections.add(tuple(path))
        elif step == [receiver, pop, ("POP",)] and path:
            path.pop()
        elif (op[:2] == ("PUTSTATIC", owner) and op[3] in scalar_kinds and names.get(op[2]) == op[3]
              and op[2] not in result):
            entry = define(step, len(step) - 1, spec, receiver=receiver)
            key = (*path, entry["key"])
            if not ID.fullmatch(entry["key"]) or key in seen or key in sections:
                raise ValueError("unknown or repeated settings path")
            seen.add(key)
            result[op[2]] = dict(entry, path=list(key), descriptor=op[3],
                                 builder=roots[0], spec=specs[0])
        else:
            raise ValueError("unrecognized static settings statement")
    if path or start != len(code) - 4 or len(result) != len(names) - 2:
        raise ValueError("unbalanced or incomplete static settings")
    return result


def attach(owners, jar, digest, reg, methods, define):
    import port_config_fields
    if not any(len(field) == 3 and field[0] == "STATIC" and field[2].endswith("$Builder;")
               for (_, method, _), body in methods.items() if method == "<fields>" for field in body):
        return
    inits = next(method_groups([reg], "--config-static-spec"))
    candidates = {}
    for (owner, method, _), body in inits.items():
        if method != "<static-config-fields>":
            continue
        for spec in SPECS:
            allowed = {f"L{spec}{suffix};" for suffix in ("", "$Builder", "$IntValue", "$BooleanValue", "$DoubleValue")}
            fields = [(name, kind) for storage, name, kind in body if kind in allowed]
            mutable = any(storage == "MUTABLE_STATIC" and kind in allowed for storage, _, kind in body)
            if (any(kind == f"L{spec}$Builder;" for _, kind in fields)
                    and any(kind in (f"L{spec}$BooleanValue;", f"L{spec}$IntValue;", f"L{spec}$DoubleValue;")
                            for _, kind in fields)):
                candidates.setdefault(owner, []).append((spec, fields, mutable))
    if not candidates:
        return
    names = {name for rows in candidates.values() for _, fields, _ in rows for name, _ in fields}
    writes = port_config_fields.references(jar, digest, names)
    for owner, rows in sorted(candidates.items()):
        row = owners.setdefault(owner, dict(descriptor="<clinit>()V", groups={}, forwarded={},
                                            values={}, initializers={}, review={}))
        try:
            if len(rows) != 1:
                raise ValueError("ambiguous static configuration builders")
            spec, fields, mutable = rows[0]
            if mutable and not any(kind == f"L{spec}$DoubleValue;" for _, kind in fields):
                raise ValueError("mutable static settings require a reviewed ranged-double initializer")
            proved = trace(inits.get((owner, "<clinit>", "()V"), []), owner, spec, fields, writes, define)
            if mutable:
                row["ranged_static_specs"] = {name: val for name, val in proved.items()
                                              if type(val["operand"]) is float}
            else:
                row["static_specs"] = proved
        except ValueError as error:
            row["review"]["<clinit>"] = dict(type="static_spec", reason=str(error))


def select(owner, row, fields, native_type, *, source="static_specs"):
    for name, policy in fields.items():
        value = row.get(source, {}).get(name)
        if not value:
            reason = row["review"].get("<clinit>", {}).get("reason", "missing static spec")
            raise ValueError(f"{owner}.{name}: {reason}")
        if (not isinstance(policy, dict) or policy.keys() != {"path", "rule"}
                or policy["path"] != value["path"]):
            raise ValueError(f"{owner}.{name}: review exact section path and key")
        yield name, dict(group=None, keys=[name], types=[native_type(value, policy["rule"])],
                         defaults=[value["operand"]], declaring=owner, config_path=value["path"],
                         builder=value["builder"], spec=value["spec"], descriptor="STATIC:" + value["descriptor"],
                         **({"bounds": value["bounds"]} if type(value["operand"]) is float else {}))
