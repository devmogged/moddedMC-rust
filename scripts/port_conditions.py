"""Lower known loader conditions to the same predicates for native code and trials."""

import re

from port_jar import CONDITIONS

MOD_ID = re.compile("[a-z][a-z0-9_-]{0,63}")
LOAD_CONDITION_KEY = re.compile(r"[a-z0-9_.-]+:load_conditions")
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


def clause(rule, loader, budget, depth=0, *, live_tags=False):
    budget[0] -= 1
    if budget[0] < 0:
        raise ValueError("oversized loader condition")
    if not isinstance(rule, dict) or depth > 16:
        raise ValueError("invalid or deeply nested loader condition")
    key = "condition" if loader == "fabric" else "type"
    kind = rule.get(key)
    if kind == f"{loader}:not" and rule.keys() == {key, "value"}:
        child = clause(rule["value"], loader, budget, depth + 1, live_tags=live_tags)
        return child[1] if child[0] == "not" else ("not", child)
    if rule.keys() == {key, "values"}:
        values = rule["values"]
        if not isinstance(values, list) or not 1 <= len(values) <= 128:
            raise ValueError("invalid loader condition list")
        if loader == "fabric" and kind == "fabric:all_mods_loaded":
            if all(isinstance(v, str) and MOD_ID.fullmatch(v) for v in values):
                return combine("and", (("mod", v) for v in values))
        if loader != "fabric" and kind in (f"{loader}:and", f"{loader}:or"):
            return combine(kind.split(":")[1], (clause(v, loader, budget, depth + 1, live_tags=live_tags) for v in values))
    if live_tags and loader == "neoforge":
        # TagEmptyCondition binds Registries.ITEM; CAA's HasFluidTagCondition binds FLUID.
        # Both ask the current reload context, not the static list of packaged mods.
        for source, field, registry, empty in (
                ("neoforge:tag_empty", "tag", "item", True),
                ("createaddition:has_fluid_tag", "fluidTag", "fluid", False)):
            if kind == source and rule.keys() == {key, field}:
                value = rule[field]
                if not isinstance(value, str) or not re.fullmatch(r"(?:[a-z0-9_.-]+:)?[a-z0-9/._-]+", value):
                    raise ValueError(f"invalid {registry} tag condition")
                name = value if ":" in value else "minecraft:" + value
                node = ("tag", registry, name)
                return ("not", node) if empty else node
    if (loader != "fabric" and kind == f"{loader}:mod_loaded" and rule.keys() == {key, "modid"}
            and isinstance(rule["modid"], str) and MOD_ID.fullmatch(rule["modid"])):
        return ("mod", rule["modid"])
    raise ValueError(f"unsupported {loader} loader condition: {kind!r}")


def condition_fields(value):
    """Retain known gates and opaque loader-extension roots when deciding eligibility."""
    return value.keys() & CONDITIONS | {
        key for key in value if isinstance(key, str) and LOAD_CONDITION_KEY.fullmatch(key)
    }


def predicate(value, *, live_tags=False):
    fields = condition_fields(value)
    unknown = fields - CONDITIONS
    if unknown:
        raise ValueError(f"unsupported loader condition field: {min(unknown)}")
    if len(fields) != 1 and not (len(fields) == 2 and "fabric:load_conditions" in fields):
        raise ValueError("ambiguous loader conditions")
    alternatives = set()
    budget = [512]
    for key in sorted(fields):
        rules = value[key]
        if not isinstance(rules, list) or not 1 <= len(rules) <= 128:
            raise ValueError("ambiguous loader conditions" if len(fields) > 1 else "invalid loader condition list")
        alternatives.add(combine("and", (clause(rule, LOADERS[key], budget, live_tags=live_tags) for rule in rules)))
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
    if op == "tag":
        return node
    if op != "mod":
        return (op, *(bind(child, aliases) for child in children))
    key, = children
    if key in {"java", "forge", "neoforge", "fabricloader", "fabric-api"}:
        raise ValueError(f"review loader dependency {key}")
    package = aliases.get(key, key)
    if not MOD_ID.fullmatch(package):
        raise ValueError(f"invalid native package ID {package!r}")
    return ("mod", package)


def evaluate(node, mods, *, tag_present=None):
    op, *children = node
    if op == "mod":
        return children[0] in mods
    if op == "tag":
        if tag_present is None:
            raise ValueError("runtime tag condition needs the loaded registry")
        return tag_present(*children)
    if op == "not":
        return not evaluate(children[0], mods, tag_present=tag_present)
    return (all if op == "and" else any)(evaluate(child, mods, tag_present=tag_present) for child in children)


def enabled(value, mods):
    return evaluate(predicate(value), mods)
