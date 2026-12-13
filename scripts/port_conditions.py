"""Evaluate known release conditions against an explicit Java pack for isolated trials."""

import re

from port_jar import CONDITIONS

MOD_ID = re.compile("[a-z][a-z0-9_-]{0,63}")


def mod_list(raw):
    ids = raw.split(",")
    if not all(MOD_ID.fullmatch(key) for key in ids) or len(ids) != len(set(ids)):
        raise ValueError("expected distinct comma-separated Java mod IDs")
    return set(ids)


def matches(rule, loader, mods, depth=0):
    if not isinstance(rule, dict) or depth > 16:
        raise ValueError("invalid or deeply nested loader condition")
    key = "condition" if loader == "fabric" else "type"
    kind = rule.get(key)
    if kind == f"{loader}:not" and rule.keys() == {key, "value"}:
        return not matches(rule["value"], loader, mods, depth + 1)
    if loader == "fabric" and kind == "fabric:all_mods_loaded" and rule.keys() == {key, "values"}:
        ids = rule["values"]
        if (isinstance(ids, list) and ids
                and all(isinstance(v, str) and MOD_ID.fullmatch(v) for v in ids)):
            return set(ids) <= mods
    if (loader != "fabric" and kind == f"{loader}:mod_loaded" and rule.keys() == {key, "modid"}
            and isinstance(rule["modid"], str) and MOD_ID.fullmatch(rule["modid"])):
        return rule["modid"] in mods
    raise ValueError(f"unsupported {loader} loader condition: {kind!r}")


def enabled(value, mods):
    fields = value.keys() & CONDITIONS
    if len(fields) != 1:
        raise ValueError("ambiguous loader conditions")
    key, = fields
    loader = {"conditions": "forge", "forge:conditions": "forge", "neoforge:conditions": "neoforge",
              "fabric:load_conditions": "fabric"}[key]
    rules = value[key]
    if not isinstance(rules, list) or not rules:
        raise ValueError("invalid loader condition list")
    # Inspect every clause, including ones after a false result. An unknown
    # clause must still appear for review instead of silently disappearing.
    return all([matches(rule, loader, mods) for rule in rules])
