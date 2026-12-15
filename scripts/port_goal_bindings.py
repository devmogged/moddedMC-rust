"""Match direct goals and reviewed families of literal constructor calls."""

import json
import math
import re
from collections import Counter
from pathlib import Path

import port_goal_dispatch
from port_jar import decode, safe_path

GOAL = "net/minecraft/world/entity/ai/goal/Goal"
FLAG = GOAL + "$Flag"
CONTROLS = {"MOVE", "LOOK", "JUMP", "TARGET"}
CADENCE = {"requiresUpdateEveryTick", "m_183429_"}
ADAPTERS = "goal-adapters.json"
NUMERIC = re.compile(r"\(L[A-Za-z0-9_$/]+;([IDF]{1,8})\)V")


def literal(owner, code, caller):
    """The caller already checked new, dup, aload_0. Never infer a custom goal's behavior."""
    if code[-1][:3] != ("INVOKESPECIAL", owner, "<init>"):
        return None
    descriptor = code[-1][3]
    outer = ""
    arguments = []
    if code[0] == ("ALOAD_0",) and owner.startswith(caller + "$"):
        # An anonymous inner goal can capture its enclosing mob and pass it to super.
        outer = "L" + re.escape(caller) + ";"
        arguments.append("THIS")
        code = code[1:]
    signature = re.fullmatch(r"\(" + outer + r"L[A-Za-z0-9_$/]+;([IFDZ]*)\)V", descriptor)
    kinds = {"I": "INT", "F": "FLOAT", "D": "DOUBLE", "Z": "INT"}
    if not signature or [op[0] for op in code[:-1]] != [kinds[c] for c in signature[1]]:
        return None
    if any(c == "Z" and op[1] not in {"0", "1"} for c, op in zip(signature[1], code)):
        return None
    return dict(descriptor=descriptor, arguments=arguments + [" ".join(op) for op in code[:-1]])


def lineage(owner, parents, hashes):
    """Bind local superclasses too. A tiny anonymous override may inherit the entire goal."""
    sources = {}
    while digest := hashes.get(("class", owner + ".class")):
        if owner in sources or owner not in parents or len(sources) >= 64:
            return {}
        sources[owner] = digest
        owner = parents[owner]
    if not sources or owner == "?":
        return {}
    digest = sources.pop(next(iter(sources)))
    return dict(sha256=digest, **({"parents": sources} if sources else {}))


def families(classes):
    """One review per distinct helper, overload, selector and set of operands."""
    groups = {}
    for owner, rows in classes.items():
        for row in rows:
            if "sdk" in row or not (args := row.get("literal")) or "sha256" not in args:
                continue
            key = row["constructor"], row["selector"], args["descriptor"], tuple(args["arguments"])
            group = groups.setdefault(key, dict(bind=key[0], selector=key[1], **args, uses=[]))
            group["uses"].append(dict(owner=owner, priority=row["priority"]))
    return sorted(groups.values(), key=lambda g: (-len(g["uses"]), g["bind"], g["descriptor"]))


def number(operand):
    prefix, value = operand.split(" ", 1)
    return (int if prefix == "INT" else float)(value)


def drafts(classes, owners):
    """Tie a shared literal constructor to unambiguous release species for review."""
    groups = {}
    for owner, rows in classes.items():
        if len(owners.get(owner, ())) != 1:
            continue
        kind, = owners[owner]
        counts = Counter(row.get("constructor") for row in rows)
        for row in rows:
            name = row.get("constructor")
            args = row.get("literal")
            if not name or counts[name] != 1 or "sdk" in row or not args or "sha256" not in args:
                continue
            descriptor = args["descriptor"]
            # Only numeric literals can use ranges. Captured instances and booleans
            # must continue to match every operand exactly.
            numeric = NUMERIC.fullmatch(descriptor)
            key = (name, descriptor, row["selector"], args["sha256"],
                   tuple(sorted(args.get("parents", {}).items())),
                   None if numeric else tuple(args["arguments"]))
            groups.setdefault(key, []).append((kind, owner, row))

    proposals = []
    for (name, descriptor, selector, sha256, parents, _), uses in groups.items():
        if len(uses) < 2:
            continue
        calls = []
        for kind, owner, row in sorted(uses, key=lambda use: use[0]):
            calls.append(dict(species=kind, owner=owner, priority=row["priority"],
                              arguments=row["literal"]["arguments"]))
            if "dispatch" in row:
                calls[-1]["dispatch"] = row["dispatch"]
        draft = dict(bind=name, descriptor=descriptor, sha256=sha256, species=[c["species"] for c in calls])
        if parents:
            draft["parents"] = dict(parents)
        if slots := port_goal_dispatch.draft(calls):
            draft["dispatch"] = slots
        if all(c["arguments"] == calls[0]["arguments"] for c in calls):
            draft["arguments"] = calls[0]["arguments"]
        else:
            values = [[number(operand) for operand in call["arguments"]] for call in calls]
            if any(not math.isfinite(n) for args in values for n in args):
                continue
            draft["ranges"] = [[min(col), max(col)] for col in zip(*values, strict=True)]
        proposals.append(dict(selector=selector, draft=draft, calls=calls))
    return sorted(proposals, key=lambda p: (-len(p["calls"]), p["draft"]["bind"], p["draft"]["descriptor"]))


def check_template(name):
    if not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_-]*", name):
        raise ValueError("invalid goal adapter check name")
    path = safe_path(Path(__file__).parent / "port_goals" / f"{name}.txt.in")
    if not path.is_file():
        raise ValueError(f"missing goal adapter check {path}")
    return path


def adapters(path, policy):
    """Only explicitly listed species may use an implementation shared by the port."""
    path = safe_path(path.with_name(ADAPTERS))
    if not path.exists():
        return {}
    specs = decode(path.read_bytes(), path)[0]
    if not isinstance(specs, list) or not specs:
        raise ValueError(f"{path}: expected a list of reviewed goal adapters")
    result = {}
    for spec in specs:
        if isinstance(spec, dict) and "navigator" in spec:
            if (spec.keys() != {"navigator", "bind", "sha256", "species"}
                    or spec["navigator"] not in ("AmphibiousSwimmer", "Swimming", "BreachingSwimmer")
                    or not isinstance(spec["bind"], str) or not re.fullmatch(r"[A-Za-z0-9_$/]+", spec["bind"])
                    or not isinstance(spec["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", spec["sha256"])):
                raise ValueError(f"{path}: invalid navigator adapter")
            name = spec["bind"]
        elif (not isinstance(spec, dict) or spec.keys() - {"parents", "arguments", "ranges", "check", "dispatch"} != {
                "bind", "sha256", "descriptor", "rust", "controls", "species"}
                or ("arguments" in spec) == ("ranges" in spec)):
            raise ValueError(f"{path}: invalid goal adapter")
        else:
            if "check" in spec:
                check = spec["check"]
                if isinstance(check, dict):
                    if not check or not isinstance(spec["species"], list) or any(k not in spec["species"] for k in check):
                        raise ValueError("goal checks must target a selected species")
                    for name in check.values():
                        check_template(name)
                else:
                    check_template(check)
            name = custom_name({k: spec[k] for k in ("bind", "sha256", "rust")})
        controls, species = spec.get("controls", []), spec["species"]
        if (not isinstance(controls, list) or not all(isinstance(c, str) for c in controls)
                or set(controls) - (CONTROLS | {"REDUCED_TICK"}) or len(set(controls)) != len(controls)
                or not isinstance(species, list) or not species or not isinstance(policy, dict)
                or any(not isinstance(k, str) or k not in policy for k in species)):
            raise ValueError(f"{name}: invalid controls or unknown species")
        port_goal_dispatch.check(spec)
        for kind in species:
            group = result.setdefault(kind, {})
            if name in group:
                raise ValueError(f"{kind}: duplicate adapter for {name}")
            group[name] = spec
    return result


def parameters(contract, ranges):
    """Parameterize a reviewed numeric overload without accepting arbitrary Java expressions."""
    descriptor, operands = contract["descriptor"], contract["arguments"]
    if operands[:1] == ["THIS"]:
        # literal() has proved an anonymous subclass captures its own enclosing mob.
        # The full descriptor and both classes remain pinned by apply().
        descriptor = re.sub(r"^\(L[A-Za-z0-9_$/]+;", "(", descriptor, count=1)
        operands = operands[1:]
    signature = NUMERIC.fullmatch(descriptor)
    if (not signature or not isinstance(ranges, list)
            or len(ranges) != len(signature[1]) or len(operands) != len(ranges)):
        raise ValueError("expected a numeric range per goal parameter")
    kinds = {"I": ("INT", "i32"), "D": ("DOUBLE", "f64"), "F": ("FLOAT", "f32")}
    args = []
    for part, operand, limits in zip(signature[1], operands, ranges, strict=True):
        prefix, rust = kinds[part]
        if (not operand.startswith(prefix + " ") or not isinstance(limits, list) or len(limits) != 2
                or not all(type(n) is int or type(n) is float and math.isfinite(n) for n in limits)):
            raise ValueError("expected two finite bounds per goal parameter")
        value = number(operand)
        if not math.isfinite(value) or not limits[0] <= value <= limits[1]:
            raise ValueError(f"goal parameter outside reviewed bounds: {operand}")
        args.append((rust, json.dumps(value)))
    return args


def parameter_tables(chosen):
    """Generate one typed lookup per stateful goal, keeping registration code shared."""
    tables = {}
    for kind, rows in chosen.items():
        for row in rows:
            sdk = row["sdk"]
            if "stateful" not in sdk:
                continue
            rust = sdk["stateful"]
            types = tuple(t for t, _ in sdk.get("parameters", ()))
            expected, lookup = tables.setdefault(rust, (types, {}))
            if types != expected or types and kind in lookup:
                raise ValueError(f"{rust}: ambiguous parameters for {kind}")
            if types:
                lookup[kind] = ", ".join(v for _, v in sdk["parameters"])
    lines = []
    if any("GoalPredicate" in types for types, _ in tables.values()):
        lines.extend(["type GoalPredicate =", f"    {port_goal_dispatch.PREDICATE};", ""])
    for rust, (types, lookup) in sorted(tables.items()):
        if lookup:
            comma = "," if len(types) == 1 else ""
            lines.extend(["#[rustfmt::skip]", f"impl {rust} {{",
                          f"    pub(crate) fn release_parameters(kind: &str) -> Option<({', '.join(types)}{comma})> {{",
                          "        match kind {"])
            lines.extend(f'            "{kind}" => Some(({args}{comma})),' for kind, args in sorted(lookup.items()))
            lines.extend(["            _ => None,", "        }", "    }", "}", ""])
    return lines


def apply(kind, rows, specs, baseline):
    # A second use of a helper in one selector needs a distinct goal key.
    seen = set()
    chosen = []
    for row in rows:
        name = row["constructor"]
        if name not in specs:
            chosen.append(row)
            continue
        spec = specs[name]
        contract = row.get("literal")
        if (not contract or not contract.get("sha256") or name in seen
                or not baseline and (contract["sha256"] != spec["sha256"]
                                     or contract.get("parents") != spec.get("parents"))
                or contract["descriptor"] != spec["descriptor"]
                or "arguments" in spec and contract["arguments"] != spec["arguments"]
                or "binding" in row and set(row["binding"]["controls"]) != set(spec["controls"])
                or ("TARGET" in spec["controls"]) != (row["selector"] == "targets")):
            raise ValueError(f"{kind}: changed or ambiguous custom constructor {name}")
        seen.add(name)
        sdk = dict(stateful=spec["rust"], controls=spec["controls"], sha256=contract["sha256"])
        check = spec.get("check")
        if isinstance(check, dict):
            check = check.get(kind)
        if check:
            sdk["check"] = check
        if "ranges" in spec:
            sdk["parameters"] = parameters(contract, spec["ranges"])
        if values := port_goal_dispatch.parameters(kind, row, spec):
            sdk.setdefault("parameters", []).extend(values)
        chosen.append(dict(row, sdk=sdk))
    if missing := specs.keys() - seen:
        raise ValueError(f"{kind}: missing custom constructor {min(missing)}")
    return chosen


def constructor_flags(owner, ops):
    """Accept literal field initialization and at most one direct EnumSet.of assignment."""
    constructor = ("INVOKESPECIAL", GOAL, "<init>", "()V")
    if not ops or ops[-1] != ("RETURN",) or ops.count(constructor) != 1:
        return None
    flags = None
    # Recent javac checks the implicit enclosing instance even if it needn't store it.
    check = [("ALOAD_1",), ("DUP",), ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                                      "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",), ("POP",)]
    i = len(check) if ops[:len(check)] == check else 0
    while i < len(ops) - 1:
        if ops[i] != ("ALOAD_0",):
            return None
        i += 1
        if ops[i] == constructor:
            i += 1
        elif (i + 1 < len(ops) and ops[i + 1][:2] == ("PUTFIELD", owner)
              and ops[i][0] in {"ALOAD_1", "ALOAD_2", "INT", "FLOAT", "DOUBLE", "ACONST_NULL"}):
            i += 2
        else:
            if flags is not None:
                return None
            flags = []
            while ops[i][:2] == ("GETSTATIC", FLAG) and ops[i][3] == "L" + FLAG + ";":
                flags.append(ops[i][2])
                i += 1
            if not flags or len(set(flags)) != len(flags) or set(flags) - CONTROLS:
                return None
            of = "(" + "Ljava/lang/Enum;" * len(flags) + ")Ljava/util/EnumSet;"
            if (ops[i] != ("INVOKESTATIC", "java/util/EnumSet", "of", of)
                    or ops[i+1] not in {("INVOKEVIRTUAL", owner, name, "(Ljava/util/EnumSet;)V")
                                        for name in ("setFlags", "m_7021_")}):
                return None
            i += 2
    return flags or []


def binding(methods, row, signature, digest):
    """Expose a candidate, never synthesize the body of an arbitrary custom goal."""
    ctor = methods.get(("<init>", signature))
    if not ctor:
        return None
    flags = constructor_flags(row["constructor"], ctor)
    if flags is None or ("TARGET" in flags) != (row["selector"] == "targets"):
        return None
    every_tick = None
    for (name, descriptor), code in methods.items():
        if name == "<init>":
            continue
        if (name not in CADENCE or every_tick is not None or descriptor != "()Z" or len(code) != 2
                or code[-1] != ("IRETURN",) or code[0] not in (("INT", "0"), ("INT", "1"))):
            return None
        every_tick = code[0][1] == "1"
    if not every_tick:
        flags.append("REDUCED_TICK")
    return dict(controls=flags, sha256=digest)


def custom_name(spec, subject="goal"):
    if (not isinstance(spec, dict) or spec.keys() != {"bind", "sha256", "rust"}
            or not all(isinstance(value, str) for value in spec.values())
            or not re.fullmatch(r"[A-Za-z0-9_$/]+", spec["bind"])
            or not re.fullmatch(r"[0-9a-f]{64}", spec["sha256"])
            or not re.fullmatch(r"crate(?:::[A-Za-z_][A-Za-z0-9_]*)+", spec["rust"])):
        raise ValueError(f"invalid custom {subject} binding")
    return spec["bind"]


def bind(row, spec, baseline):
    contract = row.get("binding")
    # The previous release only reconstructs the expected local bytes. A new
    # selection always needs the reviewed digest of the class it will run with.
    if not contract or (not baseline and contract["sha256"] != spec["sha256"]):
        raise ValueError(f"{spec['bind']}: unsupported or changed custom goal, check the Rust implementation")
    return dict(row, sdk=dict(stateful=spec["rust"], **contract))


def call(sdk, priority):
    controls = " | ".join("goal_control::" + c for c in sdk["controls"]) or "0"
    key = "_".join(re.findall("....", sdk["sha256"][:16]))
    return (f'stateful.add::<{sdk["stateful"]}>(registry, &Goal {{ kind, key: 0x{key}, '
            f'priority: {priority}, controls: {controls} }})?;')
