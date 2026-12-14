"""Lower known loader conditions to the same predicates for native code and trials."""

import re

from port_jar import CONDITIONS

MOD_ID = re.compile("[a-z][a-z0-9_-]{0,63}")
LOADERS = {"conditions": "forge", "forge:conditions": "forge", "neoforge:conditions": "neoforge",
           "fabric:load_conditions": "fabric"}


def mod_list(raw):
    ids = raw.split(",")
    if not all(MOD_ID.fullmatch(key) for key in ids) or len(ids) != len(set(ids)):
        raise ValueError("expected distinct comma-separated Java mod IDs")
    return set(ids)


def combine(op, children):
    # Conjunction and disjunction are order-independent for mod presence.
    # Inspect all children even after a false leaf so unknown flags are never hidden.
    nodes = set()
    for child in children:
        nodes.update(child[1:] if child[0] == op else [child])
    if not nodes or len(nodes) > 128:
        raise ValueError("invalid loader condition list")
    return next(iter(nodes)) if len(nodes) == 1 else (op, *sorted(nodes))


def clause(rule, loader, budget, depth=0):
    budget[0] -= 1
    if budget[0] < 0:
        raise ValueError("oversized loader condition")
    if not isinstance(rule, dict) or depth > 16:
        raise ValueError("invalid or deeply nested loader condition")
    key = "condition" if loader == "fabric" else "type"
    kind = rule.get(key)
    if kind == f"{loader}:not" and rule.keys() == {key, "value"}:
        child = clause(rule["value"], loader, budget, depth + 1)
        return child[1] if child[0] == "not" else ("not", child)
    if rule.keys() == {key, "values"}:
        values = rule["values"]
        if not isinstance(values, list) or not 1 <= len(values) <= 128:
            raise ValueError("invalid loader condition list")
        if loader == "fabric" and kind == "fabric:all_mods_loaded":
            if all(isinstance(v, str) and MOD_ID.fullmatch(v) for v in values):
                return combine("and", (("mod", v) for v in values))
        if loader != "fabric" and kind in (f"{loader}:and", f"{loader}:or"):
            return combine(kind.split(":")[1], (clause(v, loader, budget, depth + 1) for v in values))
    if (loader != "fabric" and kind == f"{loader}:mod_loaded" and rule.keys() == {key, "modid"}
            and isinstance(rule["modid"], str) and MOD_ID.fullmatch(rule["modid"])):
        return ("mod", rule["modid"])
    raise ValueError(f"unsupported {loader} loader condition: {kind!r}")


def predicate(value):
    fields = value.keys() & CONDITIONS
    if len(fields) != 1 and not (len(fields) == 2 and "fabric:load_conditions" in fields):
        raise ValueError("ambiguous loader conditions")
    alternatives = set()
    budget = [512]
    for key in sorted(fields):
        rules = value[key]
        if not isinstance(rules, list) or not 1 <= len(rules) <= 128:
            raise ValueError("ambiguous loader conditions" if len(fields) > 1 else "invalid loader condition list")
        alternatives.add(combine("and", (clause(rule, LOADERS[key], budget) for rule in rules)))
    # Cross-loader distributions may carry both representations of the same gate.
    if len(alternatives) != 1:
        raise ValueError("ambiguous loader conditions")
    node, = alternatives
    if len(repr(node)) > 8192:
        raise ValueError("oversized loader condition")
    return node


def bind(node, aliases):
    """Map loader IDs to native package IDs, leaving Minecraft itself implicit."""
    op, *children = node
    if op != "mod":
        return (op, *(bind(child, aliases) for child in children))
    key, = children
    if key in {"java", "forge", "neoforge", "fabricloader", "fabric-api"}:
        raise ValueError(f"review loader dependency {key}")
    package = aliases.get(key, key)
    if not MOD_ID.fullmatch(package):
        raise ValueError(f"invalid native package ID {package!r}")
    return ("mod", package)


def evaluate(node, mods):
    op, *children = node
    if op == "mod":
        return children[0] in mods
    if op == "not":
        return not evaluate(children[0], mods)
    return (all if op == "and" else any)(evaluate(child, mods) for child in children)


def enabled(value, mods):
    return evaluate(predicate(value), mods)
