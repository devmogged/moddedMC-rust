"""Review literal goal arguments against constructor field writes. Never select or emit native code."""

import argparse
import json
import math
import re
import zipfile
from pathlib import Path

import port_goal_bindings as bindings
import port_goals as goals

LOAD_SELF = ("LOAD", "0")
SUPER = ("INVOKESPECIAL", bindings.GOAL, "<init>", "()V")
TYPES = {"I": "INT", "Z": "INT", "D": "DOUBLE", "F": "FLOAT"}


def slots(types, start):
    for kind in types:
        yield ("LOAD", str(start))
        start += 2 if kind == "D" else 1


def assignment(owner, signature, types, ops):
    """Match each typed parameter once, independent of field assignment order."""
    prefix = [("INSTANCE",), LOAD_SELF, SUPER]
    if ops[:3] != prefix or ops[-1] != ("RETURN",):
        return None
    index = 3
    control_ops = []
    expected = dict(zip(slots(types, 1), types, strict=True))
    fields = {}
    while index < len(ops) - 1:
        if index + 2 >= len(ops) or ops[index] != LOAD_SELF:
            return None
        load = ops[index+1]
        if load[0] == "GETSTATIC":
            if control_ops:
                return None
            end = index + 1
            while end < len(ops) and ops[end][0] == "GETSTATIC":
                if len(ops[end]) != 4 or end - index > len(bindings.CONTROLS):
                    return None
                end += 1
            # Reuse the goal reader's exact EnumSet.of signature/flag checks.
            control_ops = [("ALOAD_0",), *ops[index+1:end+2]]
            index = end + 2
            continue
        if load not in expected or load in fields:
            return None
        field = ops[index+2]
        if (len(field) != 4 or field[:2] != ("PUTFIELD", owner) or field[3] != expected[load]
                or field[2] in fields.values() or not re.fullmatch(r"[a-zA-Z_$][a-zA-Z0-9_$]*", field[2])):
            return None
        fields[load] = field[2]
        index += 3
    if index != len(ops) - 1 or fields.keys() != expected.keys():
        return None
    controls = bindings.constructor_flags(owner, [("ALOAD_0",), SUPER, *control_ops, ("RETURN",)])
    if controls is not None:
        return dict(owner=owner, descriptor=signature, controls=controls, fields=[fields[slot] for slot in expected])
    return None


def field_writes(caller, goal, literal, tables, lineage):
    """Allow one exact forwarding hop through an enclosing-instance capture."""
    desc = literal["descriptor"]
    args = literal["arguments"]
    captured = args[:1] == ["THIS"]
    capture = f"L{caller};" if captured else ""
    match = re.fullmatch(r"\(" + re.escape(capture) + r"(L[a-zA-Z0-9_$/]+;)([IFDZ]{1,16})\)V", desc)
    parents = literal.get("parents", {})
    if not match or not literal.get("sha256") or len(parents) != int(captured):
        return None
    mob, numbers = match.groups()
    types = [mob, *numbers]
    operands = args[1:] if captured else args
    if len(operands) != len(numbers):
        return None
    for kind, operand in zip(numbers, operands):
        tag, _, value = operand.partition(" ")
        if (tag != TYPES[kind] or kind == "Z" and value not in {"0", "1"}
                or kind == "I" and not re.fullmatch(r"-?\d{1,10}", value)):
            return None
        try:
            if not math.isfinite(float(value)):
                return None
        except ValueError:
            return None
    owner, digest = goal, literal["sha256"]
    if captured:
        (owner, digest), = parents.items()
        signature = f"({mob}{numbers})V"
        # When no override uses the outer instance javac may omit exactly this store.
        save = [LOAD_SELF, ("LOAD", "1"), ("PUTFIELD", goal, "this$0", capture)]
        check = [("DUP",), ("INVOKESTATIC", "java/util/Objects", "requireNonNull",
                           "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",)]
        captures = [[], save, [*save[:2], *check, save[2]], [("LOAD", "1"), *check, ("POP",)]]
        forward = [LOAD_SELF, *slots(types, 2), ("INVOKESPECIAL", owner, "<init>", signature), ("RETURN",)]
        code = tables.get((goal, "<init>", desc))
        if (not goal.startswith(caller + "$") or lineage.get(goal) != owner or not digest
                or not any(code == [("INSTANCE",), *prefix, *forward] for prefix in captures)):
            return None
        desc = signature
    if lineage.get(owner) != bindings.GOAL:
        return None
    ops = tables.get((owner, "<init>", desc), [])
    if result := assignment(owner, desc, types, ops):
        result["sha256"] = digest
        result["fields"] = dict(zip(result["fields"], ["THIS", *operands], strict=True))
        return result
    return None


def review(classes, tables, lineage):
    """Only the existing reader's unbound literal sites; no change to its contracts."""
    sites = []
    for caller, rows in classes.items():
        for row in rows:
            if "literal" not in row or "sdk" in row:
                continue
            goal, literal = row["constructor"], row["literal"]
            site = dict(caller=caller, selector=row["selector"], priority=row["priority"],
                        constructor=goal, descriptor=literal["descriptor"], arguments=list(literal["arguments"]),
                        sha256=literal.get("sha256"))
            if evidence := field_writes(caller, goal, literal, tables, lineage):
                site["assignment"] = evidence
            else:
                site["unresolved"] = "unverified constructor or argument flow"
            sites.append(site)
    return sites


def select_owner(classes, owner):
    # A release can still contain a superseded entity with an almost identical name.
    if owner is None:
        return classes
    if owner not in classes:
        raise ValueError(f"no goal registration for exact owner {owner!r}")
    return {owner: classes[owner]}


def scan(jar, *, owner=None):
    visitor = goals.GoalMethods()
    release = goals.Release(jar, visitor)
    methods, = goals.method_groups([visitor], "--goals")
    classes, _ = goals.goal_classes(visitor, methods, release.hashes)
    classes = select_owner(classes, owner)
    tables = {}
    if any("literal" in row and "sdk" not in row for rows in classes.values() for row in rows):
        tables, = goals.method_groups([visitor], "--tables")
    lineage = {child: parent for child, name, parent in methods if name == "<parent>"}
    sites = review(classes, tables, lineage)
    return dict(sha256=release.sha256, review_only=True, literals=len(sites),
                mapped=sum("assignment" in site for site in sites), sites=sites)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, help="one pinned release (static inspection only)")
    parser.add_argument("--owner", help="exact internal class from the reviewed entity rules, e.g. demo/Actor")
    args = parser.parse_args(argv)
    try:
        print(json.dumps(scan(args.jar, owner=args.owner), indent=2, allow_nan=False))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
