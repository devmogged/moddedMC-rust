"""Exact, closed static Forge-family builder sequences. Never run an initializer."""

import re

from port_items import method_groups

SPECS = ("net/neoforged/neoforge/common/ModConfigSpec", "net/minecraftforge/common/ForgeConfigSpec")
STRING = "Ljava/lang/String;"

ID = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")


def expand_helper(inits, owner):
    """Inline the one private static no-argument helper called by the initializer."""
    code = inits.get((owner, "<clinit>", "()V"), [])
    if len(code) == 7 and code[-1] == ("RETURN",) and code[5][:2] == ("INVOKESTATIC", owner) \
            and code[5][-1] == "()V":
        name = code[5][2]
        calls = inits.get((owner, "<config-static-calls>", "-"), [])
        if calls.count(("CALL", name)) != 1 or ("HANDLE", name) in calls:
            raise ValueError("expected one direct startup helper call without escape")
        helper = inits.get(code[5][1:], [])
        if helper[:1] == [("STATIC",)] and helper[-1:] == [("RETURN",)]:
            return code[:5] + helper[1:]
    return None


def ignored_list(code, start, owner, spec, receiver, inits):
    """Recognize private local literal lists without interpreting their settings."""
    strings = ("STRING", "TEXT")
    builder = spec + "$Builder"
    list_type = "Ljava/util/List;"
    kind = f"L{spec}$ConfigValue;"
    a = code[start:start+4]
    if (len(a) == 4 and a[:3] == [("NEW", "java/util/ArrayList"), ("DUP",),
                                  ("INVOKESPECIAL", "java/util/ArrayList", "<init>", "()V")]
            and a[3][0] == "STORE"):
        slot = a[3][1]
        end = start + 4
        add = ("INVOKEINTERFACE", "java/util/List", "add", "(Ljava/lang/Object;)Z")
        for _ in range(64):
            item = code[end:end+4]
            if len(item) != 4 or item[0] != ("LOAD", slot) or item[1][0] not in strings \
                    or item[2:] != [add, ("POP",)]:
                break
            end += 4
    elif len(a) >= 2 and a[0][0] == "INT" and a[1] == ("ARRAY", "java/lang/String"):
        count = int(a[0][1])
        if not 0 <= count <= 64:
            return
        end = start + 2 + count * 4
        items = code[start+2:end]
        if len(items) != count * 4 or any(
            items[i*4:i*4+2] != [("DUP",), ("INT", str(i))]
            or items[i*4+2][0] not in strings or items[i*4+3] != ("AASTORE",)
            for i in range(count)
        ):
            return
        take = code[end:end+2]
        if (len(take) != 2 or take[0] != ("INVOKESTATIC", "java/util/Arrays", "asList",
                                          f"([Ljava/lang/Object;){list_type}") or take[1][0] != "STORE"):
            return
        slot = take[1][1]
        end += 2
    else:
        return
    if code[end:end+1] != [receiver]:
        return
    end += 1
    comment = ("INVOKEVIRTUAL", builder, "comment", f"({STRING})L{builder};")
    while end + 1 < len(code) and code[end][0] in strings and code[end+1] == comment:
        end += 2
    form = code[end:end+6]
    if len(form) != 6:
        return
    key, local, empty, valid, call, write = form
    if (key[0] != "STRING" or not ID.fullmatch(key[1]) or local != ("LOAD", slot)
            or empty[:5] != ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC", owner)
            or empty[-1] != "()" + STRING
            or valid[:5] != ("LAMBDA", "test", "()Ljava/util/function/Predicate;", "STATIC", owner)
            or valid[-1] != "(Ljava/lang/Object;)Z"
            or call != ("INVOKEVIRTUAL", builder, "defineListAllowEmpty",
                        f"({STRING}{list_type}Ljava/util/function/Supplier;Ljava/util/function/Predicate;){kind}")
            or write[:2] != ("PUTSTATIC", owner) or write[-1] != kind):
        return
    supplier = inits.get((owner, *empty[5:]), [])
    predicate = inits.get((owner, *valid[5:]), [])
    if (len(supplier) == 3 and supplier[0] == ("STATIC",) and supplier[1][0] in strings
            and supplier[2] == ("ARETURN",)
            and predicate == [("STATIC",), ("LOAD", "0"), ("INSTANCEOF", "java/lang/String"), ("IRETURN",)]):
        return end + 6, key[1], write[2]


def trace(code, owner, spec, fields, writes, define, *, inits=None):
    """Prove the complete builder, its section stack and each scalar destination."""
    builder = spec + "$Builder"
    builder_kind = f"L{builder};"
    root_kind = f"L{spec};"
    scalar_kinds = (f"L{spec}$BooleanValue;", f"L{spec}$IntValue;", f"L{spec}$DoubleValue;")
    non_scalar = f"L{spec}$ConfigValue;"
    kinds = (*scalar_kinds, builder_kind, root_kind, *((non_scalar,) if inits is not None else ()))
    names = {name: kind for name, kind in fields if kind in kinds}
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
    path, sections, seen, result, lists = [], set(), set(), {}, set()
    start = 5
    while start < len(code) - 4:
        opaque = ignored_list(code, start, owner, spec, receiver, inits) if inits is not None else None
        if opaque is not None:
            start, key, name = opaque
            key = (*path, key)
            if names.get(name) != non_scalar or name in lists or key in seen or key in sections:
                raise ValueError("ambiguous non-scalar setting")
            seen.add(key)
            lists.add(name)
            continue
        i = next((i for i in range(start, len(code) - 4) if code[i][0] in ("PUTSTATIC", "POP")), None)
        if i is None:
            raise ValueError("incomplete static settings statement")
        op = code[i]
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
    if path or start != len(code) - 4 or len(result) + len(lists) != len(names) - 2:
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
            allowed = {f"L{spec}{suffix};" for suffix in (
                "", "$Builder", "$IntValue", "$BooleanValue", "$DoubleValue", "$ConfigValue"
            )}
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
            code = inits.get((owner, "<clinit>", "()V"), [])
            helper = expand_helper(inits, owner)
            proved = trace(code if helper is None else helper, owner, spec, fields, writes, define,
                           inits=inits if helper is not None else None)
            row["startup_scalars"] = {name: dict(value, signature="STATIC:" + value["descriptor"])
                                      for name, value in proved.items()}
            if mutable and helper is None:
                row["ranged_static_specs"] = {name: val for name, val in proved.items()
                                              if type(val["operand"]) is float}
                if not row["ranged_static_specs"]:
                    row["review"]["<clinit>"] = dict(
                        type="static_spec", reason="mutable static settings require reviewed startup bindings"
                    )
            elif helper is None:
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
