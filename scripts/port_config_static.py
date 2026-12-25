"""Exact, closed static Forge-family builder sequences. Never run an initializer."""

import math
import re
from collections import Counter

from port_items import method_groups

SPECS = ("net/neoforged/neoforge/common/ModConfigSpec", "net/minecraftforge/common/ForgeConfigSpec")
STRING = "Ljava/lang/String;"

ID = re.compile(r"[A-Za-z_][A-Za-z_0-9]*")
DOTTED_ID = re.compile(r"[A-Za-z_][A-Za-z_0-9]*(?:\.[A-Za-z_][A-Za-z_0-9]*){0,15}")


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


def literal_list(code, start, owner, spec, receiver, inits):
    """Prove private local list construction, preserving only explicit values."""
    literals = []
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
            literals.append(item[1])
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
        literals = items[2::4]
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
        values = [op[1] for op in literals] if all(len(op) == 2 and op[0] == "STRING" for op in literals) else None
        return end + 6, key[1], write[2], values


def trace(code, owner, spec, fields, writes, define, *, inits=None, literal_lists=None):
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
        declaration = literal_list(code, start, owner, spec, receiver, inits) if inits is not None else None
        if declaration is not None:
            start, leaf, name, values = declaration
            key = (*path, leaf)
            if names.get(name) != non_scalar or name in lists or key in seen or key in sections:
                raise ValueError("ambiguous non-scalar setting")
            seen.add(key)
            lists.add(name)
            if literal_lists is not None and values is not None:
                literal_lists[name] = dict(key=leaf, values=values, path=list(key))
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
            lists = {}
            proved = trace(code if helper is None else helper, owner, spec, fields, writes, define,
                           inits=inits if helper is not None else None, literal_lists=lists)
            row.setdefault("literal_lists", {}).update(lists)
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


def local_builder_roots(code, owner, spec, declared_roots):
    """Track each initialized builder local through one helper and its own final sink."""
    builder = spec + "$Builder"
    kind = f"L{spec};"
    signature = f"(L{builder};)V"
    constructor = [("NEW", builder), ("DUP",), ("INVOKESPECIAL", builder, "<init>", "()V")]
    build = ("INVOKEVIRTUAL", builder, "build", f"(){kind}")
    if code[:1] != [("STATIC",)] or code[-1:] != [("RETURN",)]:
        return {}
    root_writes = Counter(op[2] for op in code if op[:2] == ("PUTSTATIC", owner)
                          and op[2] in declared_roots and op[3] == kind)
    if any(root_writes[name] != 1 for name in declared_roots):
        return {}
    slots, used_sinks = {}, set()
    i = 1
    while i < len(code) - 1:
        op = code[i]
        if op[0].startswith(("IF", "GOTO", "JSR")) or op[0] in {
                "RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH", "CONTROL_FLOW"}:
            return {}
        if op == constructor[0]:
            store = code[i+3:i+4]
            if code[i:i+3] != constructor or not store or store[0][0] != "STORE" or store[0][1] in slots:
                return {}
            slots[store[0][1]] = [None, None]
            i += 4
            continue
        if len(op) > 1 and op[0] in ("LOAD", "STORE", "INC") and op[1] in slots:
            slot = slots[op[1]]
            if op[0] != "LOAD" or slot[1] is not None:
                return {}
            call = code[i+1]
            if len(call) == 4 and call[:2] == ("INVOKESTATIC", owner) and call[3] == signature:
                if slot[0] is not None:
                    return {}
                slot[0] = call[1:]
                i += 2
                continue
            sink = code[i+2] if i+2 < len(code) else ()
            if (call != build or sink[:2] != ("PUTSTATIC", owner) or sink[3] != kind
                    or sink[2] not in declared_roots or sink[2] in used_sinks or slot[0] is None):
                return {}
            slot[1] = sink[2]
            used_sinks.add(sink[2])
            i += 3
            continue
        i += 1
    if not slots or used_sinks != declared_roots:
        return {}
    routes = {helper: root for helper, root in slots.values() if helper and root}
    return routes if len(routes) == len(slots) else {}


def local_config_helpers(methods, define, literal_strings):
    """Read direct scalar declarations in a local builder helper, without executing any Java code."""
    sinks = {
        owner: {name: (typ, storage == "STATIC") for storage, name, typ in fields}
        for (owner, method, _), fields in methods.items() if method == "<local-config-fields>"
    }
    calls = Counter(op for (_, method, _), body in methods.items() if method == "<local-config-calls>"
                    for op in body)
    result = []
    for owner, fields in sinks.items():
        for spec in SPECS:
            root_fields = {name for name, (typ, final) in fields.items() if final and typ == f"L{spec};"}
            if not root_fields:
                continue
            for helper, root in local_builder_roots(
                    methods.get((owner, "<clinit>", "()V"), []), owner, spec, root_fields).items():
                if calls[("CALL", *helper)] != 1 or calls[("HANDLE", *helper)]:
                    continue
                body = methods.get(helper)
                if not body:
                    continue
                try:
                    results = local_helper_body(body, sinks, methods, spec, root, define, literal_strings)
                except ValueError:
                    continue
                result.extend(results)
    return result


def bounded_factory(body, builder, string_slot, param_start):
    """Only direct scalar defines may borrow the builder; a computed key stays opaque."""
    if not body or body[:1] != [("STATIC",)] or body[-1:] != [("ARETURN",)]:
        return False
    receiver = ("LOAD", "0")
    spec = builder.removesuffix("$Builder")
    definition = ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}DDD)L{spec}$DoubleValue;")
    positions = set()
    for i, op in enumerate(body):
        if (op[0].startswith(("IF", "GOTO", "JSR"))
                or op[0] in ("RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH", "CONTROL_FLOW")
                or op in (("STORE", "0"), ("INC", "0"))):
            return False
        if op != receiver:
            continue
        a = body[i+1:i+7]
        if (len(a) != 6 or a[:2] != [("LOAD", str(string_slot)), ("LABEL_TEXT",)]
                or a[2][0] != "LOAD" or int(a[2][1]) not in param_start
                or a[3][0] != "DOUBLE" or a[4][0] != "DOUBLE" or a[5] != definition):
            return False
        positions.add(i+6)
    return bool(positions) and all(
        i in positions for i, op in enumerate(body)
        if op[0].startswith("INVOKE") and len(op) == 4 and op[1] == builder
    )


def opaque_factory_call(body, start, spec, methods, scopes):
    builder = spec + "$Builder"
    # The method has an explicit builder, one literal name and double defaults.
    # Its only touches of that borrowed argument must be direct leaf defines.
    pattern = re.compile(rf"\(L{re.escape(builder)};{STRING}(D{{1,16}})\)L[^;]+;")
    for end in range(start+3, min(start+20, len(body)-1)):
        op = body[end]
        if len(op) != 4 or op[0] != "INVOKESTATIC":
            continue
        sig = pattern.fullmatch(op[3])
        if not sig:
            continue
        count = len(sig.group(1))
        if (not scopes or end-start != 2+count or body[start+1][0] != "STRING"
                or any(token[0] != "DOUBLE" for token in body[start+2:end])
                or not bounded_factory(methods.get(op[1:], []), builder, 1, range(2, 2*count+2, 2))):
            return None
        return end+1
    return None


def opaque_local_setting(operands, call, spec):
    builder = spec + "$Builder"
    value = f"L{spec}$ConfigValue;"
    enum = f"L{spec}$EnumValue;"
    signatures = {
        ("define", f"({STRING}Ljava/lang/Object;){value}"),
        ("define", f"({STRING}Ljava/lang/Object;Ljava/util/function/Predicate;){value}"),
        ("defineList", f"({STRING}Ljava/util/List;Ljava/util/function/Predicate;){value}"),
        ("defineEnum", f"({STRING}Ljava/lang/Enum;){enum}"),
    }
    wrappers = {
        ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"): "INT",
        ("INVOKESTATIC", "java/lang/Double", "valueOf", "(D)Ljava/lang/Double;"): "DOUBLE",
    }
    if len(call) != 4 or call[:2] != ("INVOKEVIRTUAL", builder) or call[2:] not in signatures:
        raise ValueError("unknown local setting factory")
    for op in operands:
        if (op[0] in ("INT", "DOUBLE", "STRING", "TEXT")
                or op[0] == "LOAD" and op != ("LOAD", "0")
                or op[0] == "GETSTATIC" and "$Builder;" not in op[-1]
                or op in wrappers
                or op[:4] == ("LAMBDA", "test", "()Ljava/util/function/Predicate;", "STATIC")):
            continue
        raise ValueError("unproved local setting operand")
    if (call[2:] == ("define", f"({STRING}Ljava/lang/Object;){value}") and len(operands) == 2
            and operands[0][0] == wrappers.get(operands[1])):
        value = int(operands[0][1]) if operands[0][0] == "INT" else float(operands[0][1])
        if math.isfinite(value):
            return dict(operand=value, bounds=[])
    return None


def local_helper_body(body, sinks, methods, spec, root, define, literal_strings):
    builder = spec + "$Builder"
    kind = f"L{builder};"
    receiver = ("LOAD", "0")
    comment = ("INVOKEVIRTUAL", builder, "comment", f"({STRING}){kind}")
    comments = ("INVOKEVIRTUAL", builder, "comment", f"([{STRING}){kind}")
    push = ("INVOKEVIRTUAL", builder, "push", f"({STRING}){kind}")
    pop = ("INVOKEVIRTUAL", builder, "pop", f"(){kind}")
    scopes, sealed, sections, seen, result = [], [], set(), set(), []
    if body[:1] != [("STATIC",)] or body[-1:] != [("RETURN",)]:
        raise ValueError("expected straight builder helper")
    i = 1
    while i < len(body) - 1:
        op = body[i]
        if (op[0].startswith(("IF", "GOTO", "JSR"))
                or op[0] in ("RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH", "CONTROL_FLOW")
                or op in (("STORE", "0"), ("INC", "0"))):
            raise ValueError("computed builder helper")
        if op != receiver:
            if op[0].startswith("INVOKE") and len(op) == 4 and op[1] == builder:
                raise ValueError("unknown builder receiver")
            i += 1
            continue
        start = i
        factory_end = opaque_factory_call(body, i, spec, methods, scopes)
        if factory_end is not None:
            sealed.append(tuple(scopes))
            i = factory_end
            continue
        i += 1
        while i < len(body) - 1:
            if body[i][0] in ("TEXT", "STRING") and body[i+1] == comment:
                i += 2
                continue
            end = literal_strings(body, i)
            if end is not None and body[end:end+1] == [comments]:
                i = end + 1
                continue
            break
        if i >= len(body)-1:
            raise ValueError("missing helper operation")
        # A fluent sequence may pop several scopes before dropping the receiver.
        if body[i] == pop:
            while body[i] == pop and scopes:
                scopes.pop()
                i += 1
            if body[i] != ("POP",):
                raise ValueError("unknown helper pop")
            i += 1
            continue
        if body[i][0] == "STRING" and body[i+1:i+3] == [push, ("POP",)]:
            title = " ".join(body[i][1:])
            if not re.fullmatch(r"[A-Za-z0-9_ -]+", title) or len(scopes) >= 16:
                raise ValueError("invalid helper section")
            path = (*scopes, title)
            if any(other == path[:len(other)] for other in seen):
                raise ValueError("helper section shadows a leaf")
            scopes.append(title)
            sections.add(path)
            i += 3
            continue
        if i > start + 1 and body[i] == ("POP",):
            i += 1
            continue
        if body[i][0] != "STRING" or len(body[i]) != 2 or not DOTTED_ID.fullmatch(body[i][1]):
            raise ValueError("unknown helper key")
        key = (*scopes, *body[i][1].split("."))
        if (len(key) > 16 or any(key == other[:len(key)] for other in sections)
                or any(key == other[:len(key)] or other == key[:len(other)] for other in seen)):
            raise ValueError("repeated helper settings path")
        seen.add(key)
        end = next((j for j in range(i+1, min(i+25, len(body)-1))
                    if body[j][0] in ("PUTSTATIC", "POP") or body[j] == receiver), None)
        if end is None or body[end][0] != "PUTSTATIC":
            raise ValueError("unknown helper setting destination")
        _, owner, field, descriptor = body[end]
        if sinks.get(owner, {}).get(field, (None, False))[0] != descriptor:
            raise ValueError("unknown helper setting field")
        try:
            entry = define(body[start:end+1], end-start, spec, receiver=receiver, comment_varargs=True)
        except ValueError:
            # Unrequested lists, predicates and enums still reserve their paths.
            entry = opaque_local_setting(body[i+1:end-1], body[end-1], spec)
        if entry is not None:
            result.append((owner, field, dict(entry, key=key[-1], path=list(key),
                                             signature="STATIC:" + descriptor, builder="local", spec=root)))
        i = end + 1
    if scopes:
        raise ValueError("unbalanced helper settings sections")
    return [r for r in result if not any(tuple(r[2]["path"][:len(scope)]) == scope for scope in sealed)]


def attach_local(owners, jar, digest, reg, define, literal_strings):
    import port_config_fields
    methods = next(method_groups([reg], "--config-local-builders"))
    extracted = local_config_helpers(methods, define, literal_strings)
    if not extracted:
        return
    writes = port_config_fields.references(jar, digest, {name for _, name, _ in extracted})
    for owner, name, value in extracted:
        row = owners.setdefault(owner, dict(descriptor="<clinit>()V", groups={}, values={},
                                            initializers={}, forwarded={}, review={}))
        options = row.setdefault("startup_scalars", {})
        descriptor = value["signature"][len("STATIC:"):]
        if writes[name, descriptor] != 1 or name in options:
            options.pop(name, None)
            row["review"][name] = dict(type=descriptor, reason="ambiguous local builder writer")
        elif name not in row["review"]:
            options[name] = value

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
