"""Generate released tag identities and check memberships in isolated native packages."""

from collections import defaultdict
from fnmatch import fnmatchcase
from functools import cache
from pathlib import Path

import port_probe
from port_jar import reason, tag_member

PROBE = "port-tag-probe"
RESULTS = {"Y": "present", "N": "missing membership", "T": "unknown tag", "U": "unknown member",
           "R": "unregistered nested member", "E": "empty nested tag", "P": "partly registered nested tag"}
ENTITY_MEMBER = "entity membership only"
BIOME_MEMBER = "biome membership only"
MEMBERSHIP_ONLY = {"entity_type": ENTITY_MEMBER, "worldgen/biome": BIOME_MEMBER}
ACCEPT = {"present", "optional absent", "registered subset", *MEMBERSHIP_ONLY.values()}


@cache
def builtin_tags():
    """Read the same namespaces as pumpkin-codegen. A source-only checkout may omit the engine."""
    root = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/datapack/data"
    return frozenset(p.relative_to(root).as_posix() for registry in ("item", "block")
                     for p in root.glob(f"*/tags/{registry}/**/*.json"))


def preflight(checks, reports, dependencies):
    """Flag absent definitions only. The live probes decide actual membership and activation."""
    builtins = builtin_tags()
    available = {t["path"] for t in checks.get("tags", ())}
    for dep in dependencies:
        available.update(path for path in dep.data if "/tags/" in path)

    def missing(registry, entry):
        if not entry.startswith("#"):
            return None
        namespace, name = entry[1:].split(":", 1)
        if not builtins and namespace in ("minecraft", "c"):
            return None
        path = f"{namespace}/tags/{registry}/{name}.json"
        return path if path not in available and path not in builtins else None

    consumers = defaultdict(set)
    for t in checks.get("tags", ()):
        if t["required"] and (path := missing(t["registry"], t["member"])):
            consumers[path].add(t["path"])
    for recipe in checks.get("recipes", ()):
        if recipe.get("variation"):
            continue
        for cell in set(recipe["inputs"]) - {""}:
            paths = {missing("item", key) for key in cell.split(",")}
            if None not in paths:
                for path in paths:
                    consumers[path].add(recipe["path"])

    skipped = defaultdict(list)
    for package, report in sorted(reports.items()):
        for entry in report["review"]:
            if entry["path"] in consumers:
                skipped[entry["path"]].append(dict(package=package, **entry))
    rows = [dict(provider=p, consumers=sorted(paths), skipped=skipped[p]) for p, paths in consumers.items()]
    rows.sort(key=lambda row: (-len(row["consumers"]), row["provider"]))
    return dict(builtins=len(builtins), missing=rows)


def compare_preflight(preflight, issues):
    flagged = {p for row in preflight["missing"] for p in row["consumers"]}
    return dict(matched=len(flagged & issues.keys()), extra=sorted(flagged - issues.keys()),
                missed=sorted(issues.keys() - flagged))


def show_preflight(report):
    if preflight := report.get("tag_preflight"):
        rows = preflight["missing"]
        if rows:
            print(f"Missing tag definitions ({len(rows)}), subject to live verification:")
        for row in rows[:3]:
            source = row["skipped"][0] if row["skipped"] else {}
            detail = source.get("reason", "no staged declaration")
            if "missing_item" in source:
                detail += " (" + source["missing_item"] + ")"
            print(f"  {row['provider']} used by {len(row['consumers'])} paths: {detail}")


def collect(release, paths, budget):
    checks, review = [], []
    for path in paths:
        value = release.data[path][0]
        problem = release.issues.get(path) or reason(path, value, set())
        if problem or not value["values"]:
            review.append(dict(path=path, reason=problem or "empty tag"))
            continue
        if len(checks) + len(value["values"]) > budget:
            raise ValueError("more than 250000 tag entries, narrow the selection")
        namespace, _, registry, name = path[:-5].split("/", 3)
        if registry == "worldgen" and name.startswith("biome/"):
            registry, name = "worldgen/biome", name.removeprefix("biome/")
        tag = f"{namespace}:{name}"
        for member in value["values"]:
            entry, required = tag_member(member)
            checks.append(dict(path=path, registry=registry, tag=tag, member=entry, required=required))
    return checks, review


def prepare(entries, directory, packages, patterns):
    reports = []
    total = 0

    # Only an explicit registry selector opts in. Neither default, tags/*
    # nor worldgen/* should silently expand to membership-only checks.
    scopes = {registry: [p for p in patterns if f"/tags/{registry}/" in p]
              for registry in MEMBERSHIP_ONLY}

    def accepts(path):
        relative = path.partition("/")[2]
        if relative.startswith(("tags/item/", "tags/block/")):
            return True
        return any(relative.startswith(f"tags/{registry}/") and any(fnmatchcase(path, p) for p in selected)
                   for registry, selected in scopes.items())

    for report, release, paths in port_probe.stage(entries, directory, packages, patterns, PROBE, accepts):
        # This read-only membership probe may resolve a comment-only alias
        # when the caller names that exact entity tag. Wildcards stay review.
        release.resolve_entity_tag_comments(scopes["entity_type"])
        checks, review = collect(release, paths, 250_000 - total)
        reports.append(dict(report, checks=checks, review=review))
        total += len(checks)
    queries = build(directory, (check for report in reports for check in report["checks"]))
    return reports, queries


def build(directory, checks):
    groups = defaultdict(lambda: defaultdict(list))
    for check in checks:
        key = check["registry"], check["tag"]
        groups[key][check["member"]].append(check)
    rows, queries = [], []
    for (registry, tag), members in sorted(groups.items()):
        rows.append("\t".join([registry, tag, *members]) + "\n")
        queries.extend(members.values())
    port_probe.build_probe(directory, PROBE, "tags", rows)
    return queries


def member_status(status, required):
    if not required:
        if status in {"unknown member", "unregistered nested member", "empty nested tag"}:
            return "optional absent"
        if status == "partly registered nested tag":
            return "registered subset"
    return status


def apply_results(log, queries):
    for group, status in port_probe.responses("tags", log, queries, RESULTS):
        for check in group:
            result = member_status(status, check["required"])
            if label := MEMBERSHIP_ONLY.get(check.get("registry")):
                # Membership does not prove entity registration, biome
                # generation, or that the natural spawn callback will fire.
                if result == "present":
                    result = label
                elif result == "unknown member":
                    result = "unknown nested tag"
            check["status"] = result


def verify(entries, args):
    return port_probe.run("tags", PROBE, entries, args, prepare, apply_results, ACCEPT)


def compatibility(legacy, current, results, port, selected):
    """Select a provider's original Forge contributions only for missing, required pack references."""
    from port_jar import decode, local_data, safe_path

    ids = port_probe.java_ids(current.source_path)
    if len(ids) != 1 or ids != port_probe.java_ids(legacy.source_path):
        raise ValueError("expected two loader releases of the same single mod")
    mod = next(iter(ids))
    name = port_probe.package_name(port)
    needed = defaultdict(set)
    verified = set()
    packages = decode(results.read_bytes(), results)[0]
    try:
        providers = []
        for row in packages["packages"]:
            provider = row["package"] == name and row["sha256"] == current.sha256
            if provider:
                providers.append(row["package_sha256"])
            for check in row["checks"]:
                if check["required"] is not True:
                    continue
                if check["status"] == "unknown member":
                    needed[check["registry"], check["member"]].add(check["path"])
                if provider and check["status"] == "present":
                    verified.add((check["path"], check["member"]))
    except (TypeError, KeyError) as error:
        raise ValueError("expected a --verify-tags results.json") from error
    if len(providers) != 1:
        raise ValueError(f"expected one --verify-tags result for {name} at the current release")
    local = local_data(port)

    def direct(release, path):
        if path not in release.data or path in release.issues or path in release.converted:
            return None
        value = release.data[path][0]
        if reason(path, value, set()) or not value["values"]:
            return None
        if all(isinstance(v, str) and v.startswith(mod + ":") for v in value["values"]):
            return value["values"]

    rows = []
    for path in selected:
        if not path.startswith(("forge/tags/item/", "forge/tags/block/")):
            continue
        _, _, registry, suffix = path[:-5].split("/", 3)
        consumers = needed.get((registry, "#forge:" + suffix))
        if not consumers:
            continue
        modern = "c/" + path.split("/", 1)[1]
        row = dict(path=path, current=modern, consumers=sorted(consumers))
        rows.append(row)
        values = direct(legacy, path)
        if path in current.data or not values or values != direct(current, modern):
            row["reason"] = "expected identical direct contributions under forge and c"
        elif (modern not in local or
              decode(safe_path(local[modern]).read_bytes(), modern)[1] != current.hashes["data", modern]):
            row["reason"] = "current tag missing or edited locally"
        elif not all((modern, item) in verified for item in values):
            row["reason"] = "current membership unverified"
    return dict(sha256=current.sha256, package_sha256=providers[0], tags=rows)


# Runtime consumers need the released TagKey identity, not a snapshot of its
# members. Keep the typed registry together with the namespace/path so equal
# block and fluid spellings cannot be conflated by a native callback.
BINDINGS_MODULE = "src/release_tag_bindings.rs"


def _tag_field(methods, owner, name, desc, kind):
    fields = methods.get((owner, "<fields>", "-"), [])
    return fields.count((kind, name, desc)) == 1


def _tag_initializer(methods, owner, name, desc):
    from port_classfile import straight_line

    code = methods.get((owner, "<clinit>", "()V"), [])
    if (not _tag_field(methods, owner, name, desc, "STATIC")
            or len(code) > 16384 or code[:1] != [("STATIC",)]
            or code[-1:] != [("RETURN",)] or not straight_line(code)):
        raise ValueError("unproven static tag declaration: " + owner + "." + name)
    store = ("PUTSTATIC", owner, name, desc)
    if code.count(store) != 1:
        raise ValueError("ambiguous static tag declaration: " + owner + "." + name)
    return code[:code.index(store)]


def _tag_enum_arguments(methods, owner, member, arguments):
    # A selected literal enum constant, not the ordinal/name convention of
    # all enum entries. Unselected overloads need not be interpreted.
    if (owner, "<type>", "java/lang/Enum") not in methods:
        raise ValueError("tag declaration is not an enum: " + owner)
    code = _tag_initializer(methods, owner, member, f"L{owner};")
    prefix = [("NEW", owner), ("DUP",), ("STRING", member)]
    length = 5 + arguments
    site = code[-length:]
    if (len(site) != length or site[:3] != prefix
            or len(site[3]) != 2 or site[3][0] != "INT"
            or not site[3][1].isdigit() or site[-1][:3] != ("INVOKESPECIAL", owner, "<init>")):
        raise ValueError("unproven literal enum tag entry: " + owner + "." + member)
    return site[4:-1], site[-1][3]


def _enum_tag_constructor(methods, owner, signature, field, desc):
    code = methods.get((owner, "<init>", signature), [])
    prefix = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
              ("INVOKESPECIAL", "java/lang/Enum", "<init>", "(Ljava/lang/String;I)V"), ("LOAD", "0")]
    if (not _tag_field(methods, owner, field, desc, "INSTANCE") or code[:6] != prefix
            or code[-2:] != [("PUTFIELD", owner, field, desc), ("RETURN",)]):
        raise ValueError("unproven enum tag constructor: " + owner)
    return code[6:-2]


def _literal_enum_namespace(methods, owner, member):
    from port_tempt import TAG_LOCATION, TAG_PAIR

    string = "Ljava/lang/String;"
    arg, signature = _tag_enum_arguments(methods, owner, member, 1)
    if (signature != f"({string}I{string})V" or len(arg[0]) != 2 or arg[0][0] != "STRING"
            or _enum_tag_constructor(methods, owner, signature, "id", string) != [("LOAD", "3")]):
        raise ValueError("unproven tag namespace enum: " + owner + "." + member)
    location = f"L{TAG_LOCATION};"
    direct = methods.get((owner, "id", f"({string}){location}"), [])
    if direct != [("INSTANCE",), ("LOAD", "0"), ("GETFIELD", owner, "id", string), ("LOAD", "1"),
                  ("INVOKESTATIC", TAG_LOCATION, "fromNamespaceAndPath", TAG_PAIR + location), ("ARETURN",)]:
        raise ValueError("unproven namespace path constructor")
    # Resolve only the path selected by an actual non-null literal at this
    # entry. Do not implement or assume any default enum-name conversion.
    code = methods.get((owner, "id", f"(Ljava/lang/Enum;{string}){location}"), [])
    if not 1 <= len(code) <= 64 or code[0] != ("INSTANCE",):
        raise ValueError("unproven literal tag path override")
    code = code[1:]  # Branch targets are instruction indices, not row indices.
    pc, stack, seen = 0, [], set()
    while 0 <= pc < len(code) and pc not in seen:
        seen.add(pc)
        op = code[pc]
        pc += 1
        if op in (("LOAD", "0"), ("LOAD", "2")):
            stack.append("self" if op[1] == "0" else "path")
        elif (len(op) == 2 and op[0] in ("IFNULL", "IFNONNULL") and stack
                and stack.pop() == "path" and op[1].isdigit()):
            if op[0] == "IFNONNULL":
                pc = int(op[1])
        elif len(op) == 2 and op[0] in ("GOTO", "GOTO_W") and op[1].isdigit():
            pc = int(op[1])
        elif op == ("INVOKEVIRTUAL", owner, "id", f"({string}){location}") and stack == ["self", "path"]:
            stack[:] = ["location"]
        elif op == ("ARETURN",) and stack == ["location"]:
            return arg[0][1]
        else:
            break
    raise ValueError("literal namespace override does not return the supplied path")


def _tag_binding(methods, row):
    from port_tempt import TAG, TAG_LOCATION, literal_tag_helper, literal_tag_path, tag_registry, tag_create

    owner, member, kind = row["owner"], row["member"], row["kind"]
    string = "Ljava/lang/String;"
    if kind == "static_helper":
        code = _tag_initializer(methods, owner, member, TAG)
        pair = code[-2:]
        if (len(pair) != 2 or len(pair[0]) != 2 or pair[0][0] != "STRING"
                or len(pair[1]) != 4 or pair[1][:2] != ("INVOKESTATIC", owner)
                or pair[1][3] != f"({string}){TAG}"):
            raise ValueError("unproven literal static tag helper: " + owner + "." + member)
        path = pair[0][1]
        found = literal_tag_helper(methods.get((owner, pair[1][2], pair[1][3]), []))
    elif kind == "enum_literal":
        args, signature = _tag_enum_arguments(methods, owner, member, 1)
        if signature != f"({string}I{string})V" or len(args[0]) != 2 or args[0][0] != "STRING":
            raise ValueError("unproven literal enum tag path: " + member)
        path = args[0][1]
        code = _enum_tag_constructor(methods, owner, signature, row["field"], TAG)
        found = literal_tag_path(code, ("LOAD", "3"))
    else:
        namespace_owner = row["namespace_owner"]
        args, signature = _tag_enum_arguments(methods, owner, member, 2)
        ref, literal = args
        if (signature != f"({string}IL{namespace_owner};{string})V" or len(ref) != 4
                or ref[:2] != ("GETSTATIC", namespace_owner) or ref[3] != f"L{namespace_owner};"
                or len(literal) != 2 or literal[0] != "STRING"):
            raise ValueError("unproven namespace/path tag entry: " + member)
        path = literal[1]
        code = _enum_tag_constructor(methods, owner, signature, row["field"], TAG)
        if (len(code) != 6 or not (registry := tag_registry(code[0]))
                or code[1:5] != [("LOAD", "3"), ("LOAD", "0"), ("LOAD", "4"),
                    ("INVOKEVIRTUAL", namespace_owner, "id", f"(Ljava/lang/Enum;{string})L{TAG_LOCATION};")]
                or not tag_create(code[-1])):
            raise ValueError("unproven namespace/path tag constructor: " + owner)
        found = registry, _literal_enum_namespace(methods, namespace_owner, ref[2])
    if not found or found[0] != row["registry"]:
        raise ValueError("released registry differs for tag: " + owner + "." + member)
    return found[0], f"{found[1]}:{path}"


def released_tag_bindings(jar, policy, expected):
    import re
    import zipfile

    from port_factory_receivers import ClassIndex, OWNER
    from port_jar import Release, identifier
    from port_spawns import resource

    if (not isinstance(policy, dict) or policy.keys() != {"namespace", "bindings"}
            or not isinstance(policy["namespace"], str) or not identifier(policy["namespace"])
            or not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected)
            or not isinstance(policy["bindings"], dict) or not 1 <= len(policy["bindings"]) <= 128):
        raise ValueError("invalid pinned tag binding policy")
    namespace, bindings = policy["namespace"], policy["bindings"]
    owners, declarations = set(), set()
    members = {"static_helper": set(), "enum_literal": {"field"}, "enum_namespace_path": {"field", "namespace_owner"}}
    for name, rows in bindings.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,95}", name)
                or not isinstance(rows, list) or not 1 <= len(rows) <= 4):
            raise ValueError("invalid runtime tag binding name or count")
        registries = set()
        for row in rows:
            if (not isinstance(row, dict) or not isinstance(row.get("kind"), str) or row["kind"] not in members
                    or row.keys() != {"kind", "owner", "member", "registry"} | members[row["kind"]]
                    or not isinstance(row["owner"], str) or not OWNER.fullmatch(row["owner"])
                    or not isinstance(row["member"], str) or not re.fullmatch(r"[A-Za-z0-9_$]{1,128}", row["member"])
                    or not isinstance(row["registry"], str) or row["registry"] not in {"block", "item", "entity_type", "fluid"}
                    or row["registry"] in registries
                    or ("field" in row and (not isinstance(row["field"], str)
                        or not re.fullmatch(r"[A-Za-z0-9_$]{1,128}", row["field"])))
                    or ("namespace_owner" in row and (not isinstance(row["namespace_owner"], str)
                        or not OWNER.fullmatch(row["namespace_owner"])))):
                raise ValueError("invalid or duplicate registry tag source")
            source = row["owner"], row["member"], row.get("field")
            if source in declarations:
                raise ValueError("duplicate released tag source")
            declarations.add(source)
            registries.add(row["registry"])
            owners.add(row["owner"])
            if "namespace_owner" in row:
                owners.add(row["namespace_owner"])
    release = Release(jar, normalize=False)
    if release.sha256 != expected:
        raise ValueError("tag binding release changed; review its source")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.require(owners)
        methods = index.tables["--tables"]
    selected = {}
    for name, sources in sorted(bindings.items()):
        rows = [_tag_binding(methods, source) for source in sources]
        if any(not resource(tag) or tag.split(":", 1)[0] != namespace for _, tag in rows):
            raise ValueError("released tag identity lies outside reviewed namespace")
        # A TagKey may legitimately be empty or supplied by another datapack.
        # Keep the symbolic registry identity; no membership snapshot is needed.
        selected[name] = rows
    return selected


def tag_bindings_module(bindings):
    import json

    lines = ["// @generated by scripts/port_native.py --tag-bindings. Do not edit."]
    for name, rows in sorted(bindings.items()):
        values = [f"({json.dumps(registry)}, {json.dumps(tag)})" for registry, tag in rows]
        if len(rows) == 1:
            lines.append(f"pub(crate) const {name}: (&str, &str) = {values[0]};")
        else:
            lines.append(f"pub(crate) const {name}: [(&str, &str); {len(rows)}] = [")
            lines.extend(f"    {value}," for value in values)
            lines.append("];")
    return ("\n".join(lines) + "\n").encode()


# ResourceKey and TagKey have similar erased registry operands, but a damage
# source is an actual registry entry, not a tag membership. Keep the families
# distinct while using the same final-field and literal namespace authority.
DAMAGE_KEYS_MODULE = "src/release_damage_keys.rs"
_DAMAGE_KEY = "Lnet/minecraft/resources/ResourceKey;"
_DAMAGE_LOCATION = "net/minecraft/resources/ResourceLocation"
_DAMAGE_STRING = "Ljava/lang/String;"
_DAMAGE_PAIR = f"({_DAMAGE_STRING}{_DAMAGE_STRING})"
_DAMAGE_REGISTRY = "net/minecraft/core/registries/Registries"
# Minecraft 1.20.1 official names plus Forge joined.tsrg:
# jc.p and acp.a(Lacp;Lacq;)Lacp; are the exact DAMAGE_TYPE and create.
_DAMAGE_ROOTS = {("GETSTATIC", _DAMAGE_REGISTRY, field, _DAMAGE_KEY)
                 for field in ("DAMAGE_TYPE", "f_268580_")}
_DAMAGE_CREATES = {("INVOKESTATIC", _DAMAGE_KEY[1:-1], method,
                   f"({_DAMAGE_KEY}L{_DAMAGE_LOCATION};){_DAMAGE_KEY}")
                   for method in ("create", "m_135785_")}


def _damage_path(op, bound):
    if bound is not None:
        return bound if op == ("LOAD", "0") else None
    return op[1] if len(op) == 2 and op[0] == "STRING" else None


def _damage_literal_location(code, bound):
    if len(code) == 3 and code[-1] == (
            "INVOKESTATIC", _DAMAGE_LOCATION, "fromNamespaceAndPath",
            _DAMAGE_PAIR + f"L{_DAMAGE_LOCATION};"):
        namespace, path = code[:2]
    elif (len(code) == 5 and code[:2] == [("NEW", _DAMAGE_LOCATION), ("DUP",)]
          and code[-1] == ("INVOKESPECIAL", _DAMAGE_LOCATION, "<init>", _DAMAGE_PAIR + "V")):
        namespace, path = code[2:4]
    else:
        return None
    if len(namespace) != 2 or namespace[0] != "STRING" or (literal := _damage_path(path, bound)) is None:
        return None
    return namespace[1], literal


def _damage_key_expression(index, code, bound=None):
    if len(code) not in (4, 5, 7) or code[0] not in _DAMAGE_ROOTS or code[-1] not in _DAMAGE_CREATES:
        return None
    location = code[1:-1]
    if direct := _damage_literal_location(location, bound):
        return direct
    # One exact local static namespace helper, returning the supplied path
    # unchanged. No external classpath search, virtual call or recursive helper.
    if (len(location) != 2 or (literal := _damage_path(location[0], bound)) is None
            or len(location[1]) != 4 or location[1][0] != "INVOKESTATIC"
            or location[1][1].startswith("net/minecraft/")
            or location[1][3] != f"({_DAMAGE_STRING})L{_DAMAGE_LOCATION};"):
        return None
    call = location[1]
    index.require([call[1]])
    body = index.tables["--tables"].get(call[1:], [])
    if body[:1] == [("STATIC",)] and body[-1:] == [("ARETURN",)]:
        return _damage_literal_location(body[1:-1], literal)
    return None


def _damage_binding(index, owner, member):
    methods = index.tables["--tables"]
    try:
        code = _tag_initializer(methods, owner, member, _DAMAGE_KEY)
    except ValueError as error:
        raise ValueError("unproven static damage key declaration: " + owner + "." + member) from error
    if code[-1:] and code[-1] in _DAMAGE_CREATES:
        for length in (4, 5, 7):
            if found := _damage_key_expression(index, code[-length:]):
                return found
    # Registrate-era Create and Additions both have a literal key(String)
    # helper on the declaring class; prove its entire method and the original
    # literal at this field's unique initializer store.
    tail = code[-2:]
    if (len(tail) == 2 and len(tail[0]) == 2 and tail[0][0] == "STRING"
            and len(tail[1]) == 4 and tail[1][:2] == ("INVOKESTATIC", owner)
            and tail[1][3] == f"({_DAMAGE_STRING}){_DAMAGE_KEY}"):
        helper = methods.get(tail[1][1:], [])
        if (helper[:1] == [("STATIC",)] and helper[-1:] == [("ARETURN",)]
                and (found := _damage_key_expression(index, helper[1:-1], tail[0][1]))):
            return found
    raise ValueError("unproven literal damage registry key: " + owner + "." + member)


def released_damage_keys(jar, policy, expected):
    """Select real final ResourceKey<DamageType> identities, not message IDs."""
    import math
    import re
    import zipfile

    from port_factory_receivers import ClassIndex, OWNER
    from port_jar import MAX_MEMBER, Release, identifier
    from port_spawns import resource

    if (not isinstance(policy, dict) or policy.keys() != {"namespace", "owner", "bindings"}
            or not isinstance(policy["namespace"], str) or not identifier(policy["namespace"])
            or not isinstance(policy["owner"], str) or not OWNER.fullmatch(policy["owner"])
            or policy["owner"].startswith("net/minecraft/")
            or not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected)
            or not isinstance(policy["bindings"], dict) or not 1 <= len(policy["bindings"]) <= 128
            or any(not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,95}", name)
                   or not isinstance(member, str) or not re.fullmatch(r"[A-Za-z0-9_$]{1,128}", member)
                   for name, member in policy["bindings"].items())
            or len(set(policy["bindings"].values())) != len(policy["bindings"])):
        raise ValueError("invalid pinned damage key binding policy")
    namespace, owner, bindings = policy["namespace"], policy["owner"], policy["bindings"]
    release = Release(jar, normalize=False)
    if release.sha256 != expected or namespace not in port_probe.java_ids(jar):
        raise ValueError("damage key release or declared namespace changed")
    selected = {}
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"}, max_member=MAX_MEMBER)
        index.require([owner])
        for name, member in sorted(bindings.items()):
            resolved, path = _damage_binding(index, owner, member)
            ident = f"{resolved}:{path}"
            if resolved != namespace or not resource(ident) or ident in selected.values():
                raise ValueError("damage key is foreign, invalid or duplicate: " + ident)
            # The datapack entry must actually exist in this exact release.
            # Distinct damage keys can intentionally share message_id. Do not
            # infer the registry identity from that metadata or recreate it.
            data = f"{namespace}/damage_type/{path}.json"
            row = release.data.get(data)
            value = row[0] if row is not None and data not in release.issues else None
            if (not isinstance(value, dict) or not isinstance(value.get("message_id"), str)
                    or not value["message_id"] or type(value.get("exhaustion")) not in (int, float)
                    or not 0 <= value["exhaustion"] <= 3.4028235e38
                    or not math.isfinite(value["exhaustion"])
                    or value.get("scaling") not in ("never", "always", "when_caused_by_living_non_player")):
                raise ValueError("missing or invalid released damage type definition: " + ident)
            selected[name] = ident
    return selected


def damage_keys_module(bindings):
    import json

    lines = ["// @generated by scripts/port_batch.py --initial-modules damage_keys. Do not edit."]
    lines.extend(f"pub(crate) const {name}: &str = {json.dumps(ident)};"
                 for name, ident in sorted(bindings.items()))
    return ("\n".join(lines) + "\n").encode()
