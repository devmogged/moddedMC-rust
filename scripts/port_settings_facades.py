"""Trace literal primitive calls to packaged cross-loader settings interfaces."""

import hashlib
import math
import re
import zipfile

from port_classfile import class_members
from port_factory_receivers import ClassIndex, MAX_RECEIVER_CLASS, OWNER

STRING = "Ljava/lang/String;"
KEY = re.compile(r"[A-Za-z_][A-Za-z_0-9]{0,127}")
BOUNDED_PATH = re.compile(r"[A-Za-z0-9_-]+(?:/[A-Za-z0-9_-]+)*\.toml")
TYPES = (("defineBoolean", "Z", "BooleanValue", "INT"),
         ("defineInt", "III", "IntValue", "INT"),
         ("defineDouble", "DDD", "DoubleValue", "DOUBLE"))


def reference(kind):
    if kind.startswith("L") and kind.endswith(";") and OWNER.fullmatch(kind[1:-1]):
        return kind[1:-1]
    return None


def call(op, owner, name, args):
    if (len(op) == 4 and op[:3] == ("INVOKEINTERFACE", owner, name) and op[3].startswith(args)
            and (target := reference(op[3][len(args):]))):
        return target
    return None


def bootstrap(code):
    if (not 18 <= len(code) <= 4096 or code[0] != ("STATIC",) or len(code[1]) != 4
            or code[1][0] != "GETSTATIC" or not OWNER.fullmatch(code[1][1]) or not KEY.fullmatch(code[1][2])
            or not (platform := reference(code[1][3])) or not (helper := call(code[2], platform, "getConfigHelper", "()"))
            or len(code[3]) != 2 or code[3][0] != "STRING" or not BOUNDED_PATH.fullmatch(code[3][1])
            or len(code[3][1]) > 256 or not (builder := call(code[4], helper, "commonBuilder", f"({STRING})"))
            or code[5] != ("STORE", "0")):
        return None
    return builder, helper, platform, code[3][1]


def forwarded(owner, target, invocation, tables, primitive, builder):
    if len(invocation) != 4 or invocation[:2] != ("INVOKESTATIC", owner) or not KEY.fullmatch(invocation[2]):
        return False
    if invocation[3] != f"(L{builder};{target[3][1:]}":
        return False
    # Each double occupies two JVM locals, even when its value is a small integer.
    slots = (0, 1, 2, 4, 6) if primitive[0] == "D" else range(2 + len(primitive))
    return tables.get(invocation[1:]) == [
        ("STATIC",), *(("LOAD", str(slot)) for slot in slots), target, ("ARETURN",),
    ]


def literals(owner, code, tables):
    """Accept a complete one-local script, not isolated calls inside a branch."""
    root = bootstrap(code)
    if not root:
        return None
    builder, helper, platform, config = root
    field_owner = code[1][1]
    required_owners = {owner, builder, helper, platform, field_owner}
    if len(required_owners) != 5 or any(n.startswith(("java/", "net/minecraft/")) for n in required_owners):
        return None
    load = ("LOAD", "0")
    push = ("INVOKEINTERFACE", builder, "push", f"({STRING})V")
    pop = ("INVOKEINTERFACE", builder, "pop", "()V")
    build = ("INVOKEINTERFACE", builder, "build", "()V")
    if code[-3:] != [load, build, ("RETURN",)]:
        return None
    declarations = {op[1:] for op in (code[2], code[4], build)}
    scopes, paths, fields, seen_sections, rows = [], set(), set(), set(), []
    i = 6
    while i < len(code) - 3:
        if code[i] != load or i + 2 >= len(code):
            return None
        token = code[i+1]
        if token == pop:
            if not scopes:
                return None
            scopes.pop()
            declarations.add(pop[1:])
            i += 2
            continue
        if len(token) != 2 or token[0] != "STRING" or not KEY.fullmatch(token[1]):
            return None
        if code[i+2] == push:
            scopes.append(token[1])
            if len(scopes) > 8 or tuple(scopes) in seen_sections or tuple(scopes) in paths:
                return None
            seen_sections.add(tuple(scopes))
            declarations.add(push[1:])
            i += 3
            continue
        path = (*scopes, token[1])
        for name, primitive, wrapper, number in TYPES:
            end = i + 2 + len(primitive)
            if end + 1 >= len(code) - 3:
                continue
            args = code[i+2:end]
            write = code[end+1]
            result = f"L{helper}${wrapper};"
            direct = ("INVOKEINTERFACE", builder, name, f"({STRING}{primitive}){result}")
            invocation = code[end]
            if (len(write) != 4 or write[:2] != ("PUTSTATIC", owner) or write[3] != result
                    or any(len(op) != 2 or op[0] != number for op in args)
                    or not (invocation == direct or forwarded(owner, direct, invocation, tables, primitive, builder))):
                continue
            if not KEY.fullmatch(write[2]) or write[2] in fields or path in paths or path in seen_sections:
                return None
            try:
                values = [(float if number == "DOUBLE" else int)(a[1]) for a in args]
            except ValueError:
                return None
            if (number == "DOUBLE" and not all(map(math.isfinite, values))
                    or number == "INT" and any(not -(2**31) <= n < 2**31 for n in values)
                    or primitive == "Z" and values[0] not in (0, 1)
                    or len(values) == 3 and not values[1] <= values[0] <= values[2]):
                return None
            rows.append(dict(path=path, field=write[2], operand=bool(values[0]) if primitive == "Z" else values[0],
                             bounds=values[1:], declaration=direct[1:],
                             wrapper=invocation[1:] if invocation != direct else None))
            declarations.add(direct[1:])
            fields.add(write[2])
            paths.add(path)
            i = end + 2
            break
        else:
            return None
    if scopes or i != len(code) - 3 or not any(row["wrapper"] for row in rows):
        return None
    return dict(config_path=config, rows=rows), declarations, required_owners, code[1][1:]


def single_candidate(path, raw):
    return (not path.startswith("META-INF/") and len(raw) <= MAX_RECEIVER_CLASS
            and b"commonBuilder" in raw and b"defineDouble" in raw and b".toml" in raw)


def resolve_single(release, owners):
    if not 1 <= len(owners) <= 16:
        return []
    shadows = class_members(release.hashes).numeric_shadows
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--settings-facades": "<settings-facade>"})
        index.add(set(owners) - shadows)
        tables, sites = index.tables["--tables"], index.tables["--settings-facades"]
        matches = {}
        for method, body in sorted(tables.items()):
            if (method[0] in owners and method[2] == "()V"
                    and (proof := literals(method[0], body, tables))):
                matches[method] = proof
        index.add({name for _, _, names, _ in matches.values() for name in names} - shadows)
        results = []
        for method, (profile, declarations, names, platform_field) in matches.items():
            if (shadows & names or not all(("INTERFACE_INSTANCE",) in sites.get(d, ()) for d in declarations)
                    or ("STATIC", *platform_field[1:]) not in tables.get((platform_field[0], "<fields>", "-"), ())
                    or not all(sum(k[:2] == (name, "<type>") for k in tables) == 1 for name in names)):
                continue
            hashes = {f"{name}.class": release.hashes.get(("class", f"{name}.class")) for name in sorted(names)}
            if not all(hashes.values()):
                continue
            results.append(dict(
                profile, entry=method, class_sources=hashes, source_platform_field=platform_field,
                declarations=sorted(declarations), status="source_only", runtime_provider="not_resolved",
                live_defaults="not_evaluated",
            ))
        return results

def multiple_literals(owner, code):
    """Recognize a closed sequence of independent direct primitive builders."""
    if not 18 <= len(code) <= 4096 or code[0] != ("STATIC",) or code[-1] != ("RETURN",):
        return None
    profiles, configs, fields = [], set(), set()
    root = None
    i = 1
    while i < len(code) - 1:
        if len(profiles) >= 8 or i + 5 >= len(code):
            return None
        field, get_helper, path, get_builder, store = code[i:i+5]
        local = str(len(profiles))
        if (len(field) != 4 or field[0] != "GETSTATIC" or not OWNER.fullmatch(field[1])
                or not KEY.fullmatch(field[2]) or not (platform := reference(field[3]))
                or not (helper := call(get_helper, platform, "getConfigHelper", "()"))
                or len(path) != 2 or path[0] != "STRING" or len(path[1]) > 256
                or not BOUNDED_PATH.fullmatch(path[1]) or path[1] in configs
                or not (builder := call(get_builder, helper, "commonBuilder", f"({STRING})"))
                or store != ("STORE", local)):
            return None
        names = {owner, builder, helper, platform, field[1]}
        identity = (field, builder, helper, platform)
        if (len(names) != 5 or any(n.startswith(("java/", "net/minecraft/")) for n in names)
                or root is not None and root != identity):
            return None
        root = identity
        configs.add(path[1])
        load = ("LOAD", local)
        push = ("INVOKEINTERFACE", builder, "push", f"({STRING})V")
        pop = ("INVOKEINTERFACE", builder, "pop", "()V")
        comment = ("INVOKEINTERFACE", builder, "comment", f"({STRING})V")
        build = ("INVOKEINTERFACE", builder, "build", "()V")
        declarations = {get_helper[1:], get_builder[1:], build[1:]}
        scopes, paths, sections, rows = [], set(), set(), []
        i += 5
        while i < len(code) - 1:
            if code[i] != load or i + 1 >= len(code) - 1:
                return None
            token = code[i+1]
            if token == build:
                if scopes or not rows:
                    return None
                i += 2
                profiles.append((dict(config_path=path[1], rows=rows), declarations))
                break
            if token == pop:
                if not scopes:
                    return None
                scopes.pop()
                declarations.add(pop[1:])
                i += 2
                continue
            if i + 2 >= len(code) - 1:
                return None
            if code[i+2] == comment:
                # The existing table reader emits TEXT only for a bounded literal
                # string. Keep comments opaque and never use them as setting keys.
                if token != ("TEXT",) and not (
                        len(token) == 2 and token[0] == "STRING" and len(token[1]) <= 256):
                    return None
                declarations.add(comment[1:])
                i += 3
                continue
            if len(token) != 2 or token[0] != "STRING" or not KEY.fullmatch(token[1]):
                return None
            if code[i+2] == push:
                scopes.append(token[1])
                if len(scopes) > 8 or tuple(scopes) in sections or tuple(scopes) in paths:
                    return None
                sections.add(tuple(scopes))
                declarations.add(push[1:])
                i += 3
                continue
            key = (*scopes, token[1])
            for name, primitive, wrapper, number in TYPES[:2]:
                end = i + 2 + len(primitive)
                if end + 1 >= len(code) - 1:
                    continue
                args = code[i+2:end]
                write = code[end+1]
                result = f"L{helper}${wrapper};"
                direct = ("INVOKEINTERFACE", builder, name, f"({STRING}{primitive}){result}")
                if (len(write) != 4 or write[:2] != ("PUTSTATIC", owner) or write[3] != result
                        or any(len(op) != 2 or op[0] != number for op in args) or code[end] != direct):
                    continue
                if not KEY.fullmatch(write[2]) or write[2] in fields or key in paths or key in sections:
                    return None
                try:
                    values = [int(a[1]) for a in args]
                except ValueError:
                    return None
                if (any(not -(2**31) <= n < 2**31 for n in values)
                        or primitive == "Z" and values[0] not in (0, 1)
                        or len(values) == 3 and not values[1] <= values[0] <= values[2]):
                    return None
                rows.append(dict(path=key, field=write[2], operand=bool(values[0]) if primitive == "Z" else values[0],
                                 bounds=values[1:], declaration=direct[1:], wrapper=None))
                declarations.add(direct[1:])
                fields.add(write[2])
                paths.add(key)
                i = end + 2
                break
            else:
                return None
        else:
            return None
    if i != len(code) - 1 or len(profiles) < 2:
        return None
    return profiles, names, field[1:]


def multi_candidate(path, raw):
    return (not path.startswith("META-INF/") and len(raw) <= MAX_RECEIVER_CLASS
            and b"commonBuilder" in raw and b".toml" in raw
            and (b"defineBoolean" in raw or b"defineInt" in raw))


def candidate(path, raw):
    return single_candidate(path, raw) or multi_candidate(path, raw)


def candidate_groups(release, owners):
    # Preserve the old 16-owner cap independently of the additional pattern.
    # The input owners were selected during Release's bounded member visit.
    single, multi = set(), set()
    with zipfile.ZipFile(release.source_path) as archive:
        for owner in sorted(owners):
            path = owner + ".class"
            expected = release.hashes.get(("class", path))
            if not expected:
                continue
            member = archive.getinfo(path)
            if member.file_size > MAX_RECEIVER_CLASS:
                continue
            raw = archive.read(member)
            if hashlib.sha256(raw).hexdigest() != expected:
                raise ValueError("release changed during settings facade analysis")
            if single_candidate(path, raw):
                single.add(owner)
            if multi_candidate(path, raw):
                multi.add(owner)
    return single, multi


def resolve_multi(release, owners):
    if not 1 <= len(owners) <= 16:
        return []
    shadows = class_members(release.hashes).numeric_shadows
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--settings-facades": "<settings-facade>"})
        index.add(set(owners) - shadows)
        tables, sites = index.tables["--tables"], index.tables["--settings-facades"]
        matches = {}
        for method, body in sorted(tables.items()):
            if (method[0] in owners and method[2] == "()V"
                    and (proof := multiple_literals(method[0], body))):
                matches[method] = proof
        index.add({name for _, names, _ in matches.values() for name in names} - shadows)
        results = []
        for method, (profiles, names, platform_field) in matches.items():
            declarations = set().union(*(calls for _, calls in profiles))
            # Every root in the method must be proved before emitting any profile.
            if (shadows & names or not all(("INTERFACE_INSTANCE",) in sites.get(d, ()) for d in declarations)
                    or ("STATIC", *platform_field[1:]) not in tables.get((platform_field[0], "<fields>", "-"), ())
                    or not all(sum(k[:2] == (name, "<type>") for k in tables) == 1 for name in names)):
                continue
            hashes = {f"{name}.class": release.hashes.get(("class", f"{name}.class")) for name in sorted(names)}
            if not all(hashes.values()):
                continue
            results.extend(dict(
                profile, entry=method, class_sources=hashes, source_platform_field=platform_field,
                declarations=sorted(calls), status="source_only", runtime_provider="not_resolved",
                live_defaults="not_evaluated",
            ) for profile, calls in profiles)
        return results


def resolve(release, owners):
    if not owners:
        return []
    single, multi = candidate_groups(release, owners)
    return resolve_single(release, single) + resolve_multi(release, multi)
