"""Find named Java factories and bind reviewed constructor references to Rust."""

import argparse
import hashlib
import json
import re
import sys
import zipfile
from collections import Counter
from pathlib import Path

from port_classfile import constructor, straight_line as straight
from port_crafting import item
from port_items import NEO, PROPS, Registrations, method_groups, properties, registries
from port_jar import Release, changed_files, decode, safe_path, write_files
from port_native import literal

RULES = "factory-rules.json"
OUTPUT = "src/release_factories.rs"
SUPPLIER = "Ljava/util/function/Supplier;"
SIGNATURE = f"(Ljava/lang/String;{SUPPLIER})V"
PROPERTY_TYPES = {"registerItem": PROPS,
                  "registerBlock": "net/minecraft/world/level/block/state/BlockBehaviour$Properties"}


def deferred(method):
    kind = method.removeprefix("register")
    package = NEO.rsplit("/", 1)[0]
    return (f"{NEO}${kind}s", method,
            f"(Ljava/lang/String;Ljava/util/function/Function;)L{package}/Deferred{kind};")


def inputs(body):
    """Keep exact field reads so a settings change can be traced back to sibling factories."""
    return sorted({op[1:] for op in body if op[0] in {"GETSTATIC", "GETFIELD"}})


# Descriptors and operands are evidence, not values obtained by running the
# mod. A field can change on every invocation; never turn it into a constant.
PARAMETER = re.compile(r"[IZFD]|L[A-Za-z0-9_$]+(?:/[A-Za-z0-9_$]+)*;")
CONSTANTS = {"I": "INT", "Z": "INT", "F": "FLOAT", "D": "DOUBLE", "Ljava/lang/String;": "STRING"}
GETTERS = {"java/util/function/Supplier": "INVOKEINTERFACE",
           **{NEO.rsplit("/", 1)[0] + "/Deferred" + kind: "INVOKEVIRTUAL"
              for kind in ("Holder", "Block", "Item")}}


def trailing_item_components(code):
    """Only literal setters on the fresh builder passed to a custom constructor."""
    tail = code[3:]
    # stacksTo and rarity take one operand each; fireResistant takes none.
    arity = {"INT": 2, "GETSTATIC": 4, "INVOKEVIRTUAL": 4}
    if len(tail) > 5 or any(not op or len(op) != arity.get(op[0]) for op in tail):
        return None
    try:
        components, _ = properties(code, {}, {})
    except ValueError:
        return None
    # Never infer last-write-wins for a repeated setter, or silently expand
    # the supported surface when the general item reader gains new features.
    if (len(components) != sum(op[0] == "INVOKEVIRTUAL" for op in tail)
            or components.keys() - {"minecraft:rarity", "minecraft:max_stack_size", "minecraft:damage_resistant"}):
        return None
    return components


def constructor_arguments(code, descriptor):
    """Require a complete, in-order stack of simple operands for one direct new."""
    types = PARAMETER.findall(descriptor)
    if (not types or len(types) > 32 or "(" + "".join(types) + ")V" != descriptor
            or not len(types) <= len(code) <= 3 * len(types) + 5 or any(not op or "?" in op for op in code)):
        return None
    result = []
    i = 0
    for index, expected in enumerate(types):
        if i >= len(code):
            return None
        op = code[i]
        value = dict(descriptor=expected)
        if len(op) == 2 and op[0] == CONSTANTS.get(expected):
            # ReadRegistrations emits finite JVM constants, not expressions.
            if expected == "Z" and op[1] not in ("0", "1"):
                return None
            value["literal"] = op[1]
        elif expected.startswith("L") and op == ("ACONST_NULL",):
            # An explicit null argument is distinct from an unreadable one.
            value["literal"] = None
        elif expected.startswith("L") and code[i:i+3] == constructor(expected[1:-1]):
            value["new"] = expected[1:-1]
            if expected == f"L{PROPS};" and index == len(types) - 1 and i + 3 < len(code):
                if not (components := trailing_item_components(code[i:])):
                    return None
                value["components"] = components
                return result + [value]
            i += 2
        elif expected.startswith("L") and op[0] == "GETSTATIC" and len(op) == 4:
            holder = op[3][1:-1]
            if op[3] == expected:
                value["field"] = op[1:]
            elif (holder in GETTERS and op[3] == f"L{holder};"
                  and code[i+1:i+3] == [(GETTERS[holder], holder, "get", "()Ljava/lang/Object;"),
                                        ("CHECKCAST", expected[1:-1])]):
                value["supplier"] = op[1:]
                i += 2
            else:
                return None
        else:
            return None
        result.append(value)
        i += 1
    return result if i == len(code) else None


def builder_operand(code, descriptor):
    """Report one opaque fluent operand. No mappings, defaults or components are implied."""
    # Require one to three distinct unary calls on the final, freshly
    # constructed argument. The bytecode can prove their order, not whether
    # they mutate the receiver or even return the same instance.
    end = len(code)
    calls = []
    while end >= 2 and code[end - 1] and code[end - 1][0] == "INVOKEVIRTUAL":
        argument, call = code[end - 2:end]
        if (len(calls) == 3 or len(call) != 4 or len(argument) != 2 or argument[0] != "INT"
                or not isinstance(argument[1], str)
                or not re.fullmatch(r"-?(?:0|[1-9][0-9]{0,9})", argument[1])
                or not -(2 ** 31) <= int(argument[1]) < 2 ** 31):
            return None
        _, owner, name, method = call
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", name)
                or method != f"(I)L{owner};" or any(c["method"] == name for c in calls)):
            return None
        calls.append(dict(owner=owner, method=name, descriptor=method,
                          argument=dict(descriptor="I", literal=argument[1])))
        end -= 2
    if not calls or not (args := constructor_arguments(code[:end], descriptor)):
        return None
    last = args[-1]
    # Do not reinterpret rejected known Properties setters, static builders,
    # superclass methods, conversions or a nonliteral operand prefix.
    if ("new" not in last or last["new"] == PROPS
            or any("literal" not in earlier for earlier in args[:-1])
            or any(c["owner"] != last["new"] for c in calls)):
        return None
    return dict(index=len(args) - 1, **last, calls=calls[::-1])


def implementation(handle, methods):
    kind, owner, name, desc = handle[3:]
    if kind == "CONSTRUCTOR" and name == "<init>":
        return dict(constructor=owner, descriptor=desc, shape="reference")
    parameter = re.fullmatch(r"\(L([^;]+);\)L[^;]+;", desc)
    function = parameter and handle[1:3] == ("apply", "()Ljava/util/function/Function;")
    if kind != "STATIC" or not (desc.startswith("()") or function):
        return dict(review="captured or parameterized factory")
    body = methods.get((owner, name, desc))
    if not body:
        return dict(review="factory body unavailable")
    if not straight(body):
        return dict(review="conditional or unknown factory body")
    if (len(body) >= 5 and body[0] == ("STATIC",) and body[1][0] == "NEW" and body[2] == ("DUP",)
            and body[-2][:3] == ("INVOKESPECIAL", body[1][1], "<init>") and body[-1] == ("ARETURN",)):
        if function:
            if ("LOAD", "0") not in body or any(op[0] in {"STORE", "ARETURN"} for op in body[3:-2]):
                return dict(review="unverified factory input")
            return dict(constructor=body[1][1], descriptor=body[-2][3], shape="function",
                        parameter=parameter[1], reads=inputs(body),
                        code_sha256=hashlib.sha256(json.dumps(body, separators=(",", ":")).encode()).hexdigest(),
                        review="review properties and constructor arguments")
        row = dict(constructor=body[1][1], descriptor=body[-2][3], shape="supplier")
        if body[1][1] != "?" and (args := constructor_arguments(body[3:-2], row["descriptor"])):
            row["arguments"] = args
        elif body[1][1] != "?" and (builder := builder_operand(body[3:-2], row["descriptor"])):
            row["builder_operand"] = builder
        return row
    # A builder can capture an entity or block-entity constructor. Keep the
    # distinction from construction of the registry entry itself.
    nested = [op for op in body if op[0] == "LAMBDA" and op[3] == "CONSTRUCTOR"]
    if len(nested) == 1:
        return dict(constructor=nested[0][4], descriptor=nested[0][6], shape="nested",
                    review="review enclosing builder")
    if not nested and (site := return_evidence(handle, body, methods)):
        return site
    return dict(review="unresolved factory body")


def field_return(body, desc):
    """A read is a source location, never proof of a constant or an initializer."""
    if (body and len(body) == 3 and body[0] == ("STATIC",) and body[2] == ("ARETURN",)
            and len(body[1]) == 4 and body[1][0] == "GETSTATIC" and "?" not in body[1]
            and desc == "()" + body[1][3] and desc.startswith("()L") and desc.endswith(";")):
        return body[1]


def return_evidence(handle, body, methods):
    """Explain an opaque Supplier.get without treating its result as a constructor."""
    desc = handle[6]
    if ("?" in handle or handle[1:3] != ("get", "()" + SUPPLIER)
            or not desc.startswith("()L") or not desc.endswith(";")
            or not 3 <= len(body) <= 32 or body[0] != ("STATIC",) or body[-1] != ("ARETURN",)
            or any("?" in op or op[0].endswith("RETURN") for op in body[1:-1])):
        return None
    review = "return site only; review factory behavior"
    if field := field_return(body, desc):
        return dict(shape="review-field", return_site=field, review=review)
    last = body[-2]
    # Follow only a single noncapturing callback returning exactly a static
    # field. Its result belongs to that callback, not to the outer supplier.
    if (len(body) == 3 and len(last) == 7 and last[0] == "LAMBDA" and last[2:4] == (desc, "STATIC")
            and last[4] == handle[4] and (field := field_return(methods.get(last[4:]), last[6]))):
        return dict(shape="review-callback", return_site=last, callback_field=field, review=review)
    # Describe a terminal call and other instructions in the supplier. Do
    # not infer the receiver type, argument flow or effects of a builder.
    calls = {"INVOKESTATIC", "INVOKEVIRTUAL", "INVOKEINTERFACE"}
    if (len(last) != 4 or last[0] not in calls or not last[3].startswith("(")
            or last[3].partition(")")[2] != desc[2:]):
        return None
    prefix = body[1:-2]
    # A fresh builder is an input, not a constructor for the result.
    if (last[0] == "INVOKEVIRTUAL" and prefix[:3] == [
            ("NEW", last[1]), ("DUP",), ("INVOKESPECIAL", last[1], "<init>", "()V")]):
        prefix = prefix[3:]
    allowed = {"GETSTATIC", "LAMBDA", "STRING", "INT", "ACONST_NULL", "ARRAY", "DUP", "CHECKCAST", "AASTORE"}
    if all(op[0] in allowed or op[0] in calls for op in prefix):
        return dict(shape="review-call", return_site=last, reads=inputs(body),
                    preceding_calls=[op for op in body[1:-2] if op[0].startswith("INVOKE")], review=review)


def discover(methods):
    """Report evidence only. A name/supplier pair alone does not establish a registry or behavior."""
    holders = {method: registries(methods, method.removeprefix("register").upper())
               for method in PROPERTY_TYPES}
    for caller, code in sorted(methods.items()):
        for i, handle in enumerate(code):
            if handle[0] != "LAMBDA" or i < 2 or i + 1 == len(code) or code[i - 1][0] != "STRING":
                continue
            call = code[i + 1]
            if (call[0] not in {"INVOKESTATIC", "INVOKEVIRTUAL", "INVOKEINTERFACE"}
                    or not handle[2].startswith("()L")
                    or not call[3].startswith(f"(Ljava/lang/String;{handle[2][2:]})")):
                continue
            row = dict(path=code[i - 1][1], caller=caller, register=call[1:], opcode=call[0],
                       factory=handle[4:], **implementation(handle, methods))
            if (call[2] in holders and call[1:] == deferred(call[2]) and code[i - 2][0] == "GETSTATIC"
                    and (namespace := holders[call[2]].get(code[i - 2][1:]))):
                row["namespace"] = namespace
            if caller[1:] != ("<clinit>", "()V") or not straight(code):
                row["review"] = "outside an unconditional class initializer"
                row.pop("builder_operand", None)
            yield row


def scan(jar, *, digest=None, owner=None):
    from port_arch_factories import REGISTER_MARKER, links
    from port_neo_block_items import links as neo_links
    from port_factory_block_entities import resolve as block_entity_evidence
    from port_factory_components import resolve as component_evidence
    from port_factory_compost import evidence as compost_evidence
    from port_factory_crafting_serializers import resolve as crafting_serializer_evidence
    from port_factory_item_guards import guarded_items
    from port_factory_receivers import returned
    from port_factory_serializers import resolve as serializer_evidence
    from port_factory_variants import variant_families

    reader = Registrations()
    reader.markers = (owner.encode(),) if owner else (b"(Ljava/lang/String;Ljava/util/function/",
                                                      b"(Ljava/lang/String;Lcom/tterrag/registrate/")
    reader.markers = (*reader.markers, REGISTER_MARKER)
    release = Release(jar, reader, normalize=False)
    if digest and digest != release.sha256:
        raise ValueError("release changed during factory analysis")
    methods = next(method_groups([reader], "--tables"))
    rows = list(discover(methods))
    for row in rows:
        if "constructor" in row:
            row["source"] = release.hashes.get(("class", row["constructor"] + ".class"))
        if "constructor" in row or "return_site" in row:
            row["factory_source"] = release.hashes.get(("class", row["factory"][0] + ".class"))
    report = dict(jar=str(jar), sha256=release.sha256, factories=rows)
    if evidence := variant_families(reader, methods, release.hashes):
        returned(evidence, release.source_path, release.hashes)
        report["variant_families"] = evidence
        if guards := guarded_items(evidence, methods, release.hashes):
            report["item_guards"] = guards
        if builders := block_entity_evidence(release, methods, rows, evidence):
            report["block_entity_factory_links"] = builders
    if components := component_evidence(release, methods, rows):
        report["component_codec_fields"] = components
    if serializers := serializer_evidence(release, rows):
        report["serializer_holder_fields"] = serializers
    if crafting := crafting_serializer_evidence(release):
        report["crafting_serializer_factories"] = crafting
    if paired := links(rows, methods, release.hashes) + neo_links(rows, methods, release.hashes):
        report["block_item_links"] = paired
        if conditional := compost_evidence(release, methods, paired):
            report["guarded_compost"] = conditional
    return report, reader.labels


def select(jar, port, *, digest=None):
    rule = decode(safe_path(port / RULES).read_bytes(), RULES)[0]
    return resolve(jar, rule, digest=digest)


def group(rule, specification):
    """Add an explicitly named method group without changing existing bindings."""
    if not specification:
        return rule
    name, method, labels = specification
    if (not re.fullmatch("[a-z][a-z0-9_]*", name) or not re.fullmatch("[A-Za-z_$][A-Za-z0-9_$]*", method)
            or not re.fullmatch(r"[a-z0-9_-]+(?:\.[a-z0-9_-]+)*", labels)):
        raise ValueError("invalid factory group, registration method or label prefix")
    groups = rule.setdefault("groups", {})
    nested = groups.setdefault(name, dict(method=method, labels=labels, bindings={}))
    if nested["method"] != method or nested["labels"] != labels:
        raise ValueError(f"review changed factory group {name}")
    return nested


def resolve(jar, rule, *, digest, additions=(), factory_group=()):
    """Validate all bindings, including explicitly requested paths on the locked release."""
    if (not isinstance(rule, dict) or rule.keys() - {"owner", "method", "namespace", "labels", "bindings", "groups"}
            or not all(isinstance(rule.get(key), str) and rule[key] for key in ("owner", "namespace"))
            or not isinstance(rule.get("groups", {}), dict)):
        raise ValueError(f"invalid {RULES}")
    owner = rule["owner"].replace(".", "/")
    # Loader registries and sibling groups may be declared in another class.
    external = rule.get("method") in PROPERTY_TYPES or any(
        isinstance(g, dict) and ("owner" in g or g.get("method") in PROPERTY_TYPES)
        for g in rule.get("groups", {}).values())
    report, labels = scan(jar, digest=digest, owner=None if external else owner)
    active = group(rule, factory_group)
    selected, remaining, sources, methods = {}, [], {}, set()
    for name, family in [("", rule), *sorted(rule.get("groups", {}).items())]:
        if (not isinstance(family, dict) or (family is not rule and (
                not re.fullmatch("[a-z][a-z0-9_]*", name)
                or family.keys() - {"owner"} != {"method", "labels", "bindings"}
                or not isinstance(family.get("owner", owner), str) or not family.get("owner", owner)))
                or not all(isinstance(family.get(k), str) and family[k] for k in ("method", "labels"))
                or not isinstance(family.get("bindings"), dict)
                or not (family["bindings"] or (family is active and additions))
                or family["method"] in methods):
            raise ValueError(f"invalid or repeated factory group in {RULES}")
        methods.add(family["method"])
        caller = family.get("owner", owner).replace(".", "/")
        bound, other, owners = resolve_group(report, labels, caller, rule["namespace"], family,
                                             additions if family is active else ())
        prefix = name + "_" if name else ""
        for path in [*bound, *other]:
            key = prefix + path
            if key in selected or key in remaining:
                raise ValueError(f"ambiguous factory constant {key}")
            if path in bound:
                selected[key] = bound[path]
                sources[key] = owners[path]
            else:
                remaining.append(key)
    return selected, sorted(remaining), sources


def reviewed(row, target, method, namespace):
    """Bind identifiers and labels only. Configured factories require a reviewed method fingerprint."""
    if not row or not row.get("source"):
        return False
    if method in PROPERTY_TYPES and row["register"] == deferred(method):
        if row.get("namespace") != namespace or row["opcode"] != "INVOKEVIRTUAL":
            return False
        parameter = PROPERTY_TYPES[method]
        if isinstance(target, dict):
            return (row.get("shape") == "function" and row.get("parameter") == parameter
                    and row.get("review") == "review properties and constructor arguments"
                    and target == {"constructor": row["constructor"].replace("/", "."),
                                   "code_sha256": row["code_sha256"]})
        descriptor = f"(L{parameter};)V"
    else:
        if row["opcode"] != "INVOKESTATIC":
            return False
        descriptor = "()V"
    return (isinstance(target, str) and not row.get("review") and row.get("shape") == "reference"
            and row["factory"] == (target.replace(".", "/"), "<init>", descriptor))


def resolve_group(report, labels, owner, namespace, rule, additions):
    method = rule["method"]
    registrations = {(owner, method, SIGNATURE)}
    if method in PROPERTY_TYPES:
        registrations.add(deferred(method))
    candidates = [row for row in report["factories"] if row["register"] in registrations
                  and row["caller"][0] == owner]
    found = {}
    for row in candidates:
        key = row["path"]
        if key in found:
            raise ValueError(f"ambiguous factory {key}")
        found[key] = row
    for key in additions:
        if key not in rule["bindings"]:
            row = found.get(key, {})
            if row.get("shape") != "reference":
                raise ValueError(f"review missing or indirect factory {key}")
            rule["bindings"][key] = row["constructor"].replace("/", ".")
    selected, sources = {}, {}
    for key, target in sorted(rule["bindings"].items()):
        row = found.pop(key, None)
        if not re.fullmatch("[a-z][a-z0-9_]*", key) or not reviewed(row, target, method, namespace):
            raise ValueError(f"review missing, conditional or changed constructor for {key}")
        label = labels.get(namespace, {}).get(f"{rule['labels']}.{key}")
        if not isinstance(label, str) or not label or not label.isprintable():
            raise ValueError(f"missing or ambiguous label for {key}")
        selected[key] = (item(f"{namespace}:{key}"), label)
        sources[key] = row["constructor"] + ".class"
    return selected, sorted(found), sources


def module(selected):
    lines = ["//! Generated by scripts/port_factories.py from reviewed Java constructor references.", ""]
    for key, (identifier, label) in sorted(selected.items()):
        lines.extend(["#[rustfmt::skip]",
                      f"pub(crate) const {key.upper()}: (&str, &str) = ({literal(identifier)}, {literal(label)});"])
    return ("\n".join(lines) + "\n").encode()


def reviewed_checks(jar, port, scenarios):
    """Resolve test links only against the recorded release and unchanged factory outputs."""
    import port_checks
    import port_hooks
    import port_modules
    import port_plan
    import port_probe

    path = safe_path(port / "hook-checks.json")
    inputs = port_modules.snapshot(port, ["factory"])
    inputs[path] = path.read_bytes()
    rules, _ = decode(inputs[path], path)
    lock = port_modules.read_lock(port)
    if not lock or "factory" not in lock["modules"]:
        raise ValueError("bind the factory module before linking a check")
    package = port_probe.package_name(port)
    if (not scenarios or package != lock["package"]
            or any(package not in port_checks.packages(port_checks.fixture(name)) for name in scenarios)):
        raise ValueError(f"expected scenarios loading {package}")
    selected, _, sources = select(jar, port, digest=lock["sha256"])
    raw = module(selected)
    if (raw != (inputs[port / OUTPUT] or b"").replace(b"\r\n", b"\n")
            or port_modules.describe(port, "factory", raw) != lock["modules"]["factory"]):
        raise ValueError("review changed factory module or rules")
    row, = port_hooks.report([dict(port=str(port), jar=str(jar))])["releases"]
    if row.get("stale") or row["sha256"] != lock["sha256"]:
        raise ValueError("release changed or stale hook checks")
    output = dict(family="factory", sources=sources)
    port_plan.factory_checks([output], row)
    return path, inputs, rules, output["checks"]


def append_checks(path, inputs, rules, additions, write):
    if write and any(rules.get(site) != action for site, action in additions.items()):
        import port_modules
        if port_modules.read_inputs(inputs) != inputs:
            raise ValueError("factory inputs or hook checks changed during analysis")
        write_files({path: (json.dumps({**rules, **additions}, indent=2) + "\n").encode()})
    return additions


def cover_checks(jar, port, keys, scenarios, *, write=False):
    """Associate a joint scenario with all participating, already reviewed handlers."""
    path, inputs, rules, checks = reviewed_checks(jar, port, scenarios)
    additions = {}
    for key in keys:
        check = checks.get(key, {})
        if check.get("status") != "linked":
            raise ValueError(f"expected a reviewed server override for {key}")
        site = check["handler"]
        action = rules[site]
        names = list(dict.fromkeys([*action["scenarios"], *scenarios]))
        additions[site] = dict(action, scenarios=names)
    return append_checks(path, inputs, rules, additions, write)


def link_check(jar, port, key, like, scenarios, review, *, write=False):
    """Reuse a reviewed sibling's Rust module and checklist entry for one exact override."""
    if not review.strip():
        raise ValueError("expected review notes")
    path, inputs, rules, checks = reviewed_checks(jar, port, scenarios)
    target, template = (checks.get(k, {}) for k in (key, like))
    if (target.get("status") not in ("unlinked", "linked") or template.get("status") != "linked"
            or target["sdk"] != template["sdk"] or not template.get("rust") or not template.get("mechanic")
            or target["handler"] == template["handler"]):
        raise ValueError("choose distinct, unambiguous server overrides with the same SDK operation")
    site = target["handler"]
    action = dict(rust=template["rust"], mechanic=rules[template["handler"]]["mechanic"],
                  scenarios=scenarios, review=review)
    if site in rules and rules[site] != action:
        raise ValueError(f"already reviewed {site}")
    return append_checks(path, inputs, rules, {site: action}, write)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="one JAR or a port_batch manifest")
    parser.add_argument("--port", type=Path, help="bind factories from a single reviewed release")
    parser.add_argument("--write", action="store_true", help="create a reviewed module or append a check")
    operation = parser.add_mutually_exclusive_group()
    operation.add_argument("--item-properties", "--tools", dest="tools", action="store_true", help="generate registered durability, foil, fire resistance and enchantability from exact gameplay factories")
    operation.add_argument("--repair", action="store_true", help="generate native item/field-repair material selectors")
    operation.add_argument("--drink-timing", action="store_true", help="generate pinned native drink timelines")
    operation.add_argument("--item-cooldowns", action="store_true", help="generate pinned released item cooldown and action wear operands")
    operation.add_argument("--scalar-components", action="store_true", help="generate exact released scalar item component keys and accessors")
    operation.add_argument("--link-check", metavar="PATH", help="bind a server scenario to a reviewed factory")
    operation.add_argument("--cover", nargs="+", metavar="PATH", help="append scenarios to reviewed factories")
    parser.add_argument("--like", metavar="SIBLING", help="reuse this binding's Rust module and mechanic")
    parser.add_argument("--scenario", action="append", default=[])
    parser.add_argument("--review", help="what the new check covers")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.tools:
            from port_item_profiles import released_tool_module
            if not args.port or args.like or args.scenario or args.review:
                parser.error("--tools takes a port directory and optional --write")
            rule = safe_path(args.port / "tool-rules.json")
            target = safe_path(args.port / "src" / "release_tool_properties.rs")
            policy = json.loads(rule.read_bytes())
            if args.write and isinstance(policy, dict) and "native_armor_components" in policy:
                raise ValueError("native armor tool modules are receipt-owned; use --modules")
            generated = released_tool_module(args.source, policy)
            if args.write:
                target.write_bytes(generated)
            elif not target.is_file() or target.read_bytes().replace(b"\r\n",b"\n") != generated:
                raise ValueError("registered tool module is stale")
            print(f"checked {target}")
            return 0
        if args.drink_timing:
            from port_item_profiles import DRINK_TIMING_MODULE, DRINK_TIMING_RULES, released_drink_module
            if not args.port or args.like or args.scenario or args.review or args.json:
                parser.error("--drink-timing requires --port and an optional --write")
            policy = safe_path(args.port / DRINK_TIMING_RULES)
            output = safe_path(args.port / DRINK_TIMING_MODULE)
            rules, _ = decode(policy.read_bytes(), policy)
            result = released_drink_module(args.source, rules)
            files = changed_files({output: result}, {}, args.write)
            if args.write:
                write_files(files)
            print(f"{output}: {len(files)} changed")
            return int(bool(files) and not args.write)
        if args.item_cooldowns:
            from port_item_profiles import ITEM_COOLDOWN_MODULE, ITEM_COOLDOWN_RULES, released_cooldown_module
            if not args.port or args.like or args.scenario or args.review or args.json:
                parser.error("--item-cooldowns requires --port and an optional --write")
            policy = safe_path(args.port / ITEM_COOLDOWN_RULES)
            output = safe_path(args.port / ITEM_COOLDOWN_MODULE)
            rules, _ = decode(policy.read_bytes(), policy)
            result = released_cooldown_module(args.source, rules)
            files = changed_files({output: result}, {}, args.write)
            if args.write:
                write_files(files)
            print(f"{output}: {len(files)} changed")
            return int(bool(files) and not args.write)
        if args.scalar_components:
            from port_factory_components import SCALAR_COMPONENT_MODULE, released_scalar_components_module
            if not args.port or args.like or args.scenario or args.review or args.json:
                parser.error("--scalar-components requires --port and an optional --write")
            policy = safe_path(args.port / "scalar_components-rules.json")
            output = safe_path(args.port / SCALAR_COMPONENT_MODULE)
            rules, _ = decode(policy.read_bytes(), policy)
            if args.write and isinstance(rules, dict) and "native_stack_bindings" in rules:
                raise ValueError("native scalar stack modules are receipt-owned; use --modules")
            pin = None
            if isinstance(rules, dict) and not ({"archive", "sha256"} & rules.keys()):
                from port_modules import read_lock
                lock = read_lock(args.port)
                if lock is None:
                    raise ValueError("initial scalar component generation requires an exact release pin")
                pin = lock["sha256"]
            result, _ = released_scalar_components_module(args.source, rules, pin)
            files = changed_files({output: result}, {}, args.write)
            if args.write:
                write_files(files)
            print(f"{output}: {len(files)} changed")
            return int(bool(files) and not args.write)
        if args.repair:
            from port_food_predicates import release_repair_module
            if not args.port or args.like or args.scenario or args.review or args.json:
                parser.error("--repair requires --port and an optional --write")
            policy = safe_path(args.port / "repair-rules.json")
            output = safe_path(args.port / "src/release_repair.rs")
            rules, _ = decode(policy.read_bytes(), policy)
            result = release_repair_module(args.source, rules)
            files = changed_files({output: result}, {}, args.write)
            if args.write:
                write_files(files)
            print(f"{output}: {len(files)} changed")
            return int(bool(files) and not args.write)
        if args.cover:
            if not (args.port and args.scenario) or args.like is not None or args.review is not None:
                parser.error("--cover takes --port and --scenario without --like or --review")
            result = cover_checks(args.source, args.port, args.cover, args.scenario, write=args.write)
            print(json.dumps(result, indent=2))
            return 0
        if args.link_check is not None:
            if not (args.port and args.like and args.scenario and args.review):
                parser.error("--link-check requires --port, --like, --scenario and --review")
            result = link_check(args.source, args.port, args.link_check, args.like, args.scenario, args.review,
                                write=args.write)
            print(json.dumps(result, indent=2))
            return 0
        if args.like is not None or args.scenario or args.review is not None:
            parser.error("choose --link-check or --cover to bind scenarios")
        if args.port:
            selected, remaining, _ = select(args.source, args.port)
            files = changed_files({args.port / OUTPUT: module(selected)}, {}, args.write)
            if args.write:
                write_files(files)
            print(f"{len(selected)} bound, {len(remaining)} unbound, {len(files)} changed")
            return int(bool(files) and not args.write)
        if args.write:
            parser.error("--write requires --port")
        entries = ([dict(jar=str(args.source))] if args.source.suffix.lower() == ".jar"
                   else decode(args.source.read_bytes(), args.source)[0])
        if (not isinstance(entries, list) or not entries
                or not all(isinstance(e, dict) and isinstance(e.get("jar"), str) for e in entries)):
            raise ValueError("expected a nonempty manifest of JARs")
        reports = []
        for entry in entries:
            report, _ = scan(entry["jar"])
            report["port"] = entry.get("port")
            if args.json:
                reports.append(report)
            else:
                if families := report.get("variant_families"):
                    ids = sum(len(f["variants"]) for f in families)
                    print(entry.get("port", entry["jar"]), f"{ids} forwarded block IDs at {len(families)} review sites")
                if guards := report.get("item_guards"):
                    print(entry.get("port", entry["jar"]), f"{len(guards)} guarded item-registration loops (review only)")
                if serializers := report.get("serializer_holder_fields"):
                    print(entry.get("port", entry["jar"]), f"{len(serializers)} serializer holder sources (review only)")
                if components := report.get("component_codec_fields"):
                    print(entry.get("port", entry["jar"]), f"{len(components)} component codec sets (review only)")
                if pairs := report.get("block_item_links"):
                    print(entry.get("port", entry["jar"]), f"{len(pairs)} exact block-item holder links (review only)")
                if entities := report.get("block_entity_factory_links"):
                    print(entry.get("port", entry["jar"]), f"{len(entities)} local block-entity suppliers (review only)")
                if guarded := report.get("guarded_compost"):
                    print(entry.get("port", entry["jar"]), f"{len(guarded)} platform-guarded compost calls (review only)")
                counts = Counter(row.get("shape", "unresolved") for row in report["factories"])
                typed = sum("arguments" in row for row in report["factories"])
                print(entry.get("port", entry["jar"]), dict(counts),
                      f"{typed}/{counts['supplier']} suppliers with typed arguments (review only)")
        if args.json:
            print(json.dumps(reports, sort_keys=True, indent=2))
        return 0
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
