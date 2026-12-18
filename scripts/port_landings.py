"""Recognize exact Minecraft block landing overrides without running the release."""

import argparse
import hashlib
import json
import math
import re
from collections import Counter
from pathlib import Path

import port_actions
from port_items import Registrations, method_groups
from port_jar import Release, decode, safe_path

MC = "net/minecraft/"
LEVEL = MC + "world/level/Level"
STATE = MC + "world/level/block/state/BlockState"
POS = MC + "core/BlockPos"
ENTITY = MC + "world/entity/Entity"
SOURCES = MC + "world/damagesource/DamageSources"
SOURCE = MC + "world/damagesource/DamageSource"
PROP = MC + "world/level/block/state/properties/Property"
BOOL = PROP.removesuffix("Property") + "BooleanProperty"
FALL = f"(L{LEVEL};L{STATE};L{POS};L{ENTITY};F)V"
REBOUND = f"(L{MC}world/level/BlockGetter;L{ENTITY};)V"
PARENTS = (
    MC + "world/level/block/Block",
    MC + "world/level/block/state/BlockBehaviour",
    "org/violetmoon/zeta/block/ZetaBlock",
    "org/violetmoon/zeta/block/ZetaFlammableBlock",
)
OVERRIDES = {"fallOn": FALL, "updateEntityAfterFallOn": REBOUND}
TARGETS = {f"{owner}.{name}{desc}" for owner in PARENTS for name, desc in OVERRIDES.items()}
STATE_OP = "moddedmc:state_landing.set"
DAMAGE_OP = "moddedmc:block_physics.set_landing_damage_multiplier"
NAME = re.compile(r"[a-z][a-z0-9_]{0,63}")
FORWARD = [("LOAD", str(n)) for n in range(6)]
DAMAGE_END = [
    ("INVOKEVIRTUAL", SOURCES, "fall", f"()L{SOURCE};"),
    ("INVOKEVIRTUAL", ENTITY, "causeFallDamage", f"(FFL{SOURCE};)Z"),
    ("POP",),
]
LOAD_STATE = [("LOAD", "1"), ("LOAD", "3"), ("INVOKEVIRTUAL", LEVEL, "getBlockState", f"(L{POS};)L{STATE};")]
READ_BOOL = [("INVOKEVIRTUAL", STATE, "getValue", f"(L{PROP};)Ljava/lang/Comparable;"),
             ("CHECKCAST", "java/lang/Boolean"), ("INVOKEVIRTUAL", "java/lang/Boolean", "booleanValue", "()Z")]


def scale(op):
    if len(op) != 2 or op[0] != "FLOAT":
        raise ValueError("expected a literal float multiplier")
    value = float(op[1])
    if not math.isfinite(value) or not 0 <= value <= 1:
        raise ValueError("expected a finite cushion multiplier from zero to one")
    return value


def damage(ops):
    """Require the original falling entity, original distance and fall damage source."""
    sources = {("LOAD", "1"): LEVEL, ("LOAD", "4"): ENTITY}
    if (len(ops) not in (8, 9) or ops[:2] != FORWARD[4:]
            or ops[-3:] != DAMAGE_END or ops[-5] not in sources
            or ops[-4] != ("INVOKEVIRTUAL", sources[ops[-5]], "damageSources", f"()L{SOURCES};")):
        raise ValueError("expected unchanged entity, distance and fall damage")
    if len(ops) == 8:
        return {"damage": scale(ops[2])}
    field = ops[2]
    if (len(field) != 4 or field[0] != "GETSTATIC" or field[3] != "D"
            or "?" in field or ops[3] != ("D2F",)):
        raise ValueError("unsupported damage multiplier source")
    return {"damage_field": f"{field[1]}.{field[2]}:{field[3]}"}


def property_name(owner, field, methods):
    """Resolve the actual BooleanProperty key, never lowercase a Java field name."""
    if (len(field) != 4 or field[:2] != ("GETSTATIC", owner) or field[3] != f"L{BOOL};"
            or ("STATIC", *field[2:]) not in methods.get((owner, "<fields>", "-"), ())):
        raise ValueError("expected a final local BooleanProperty")
    code = methods.get((owner, "<clinit>", "()V"), [])
    target = ("PUTSTATIC", *field[1:])
    if (not code or code[0] != ("STATIC",) or code[-1] != ("RETURN",) or code.count(target) != 1
            or any(op[0].startswith(("IF", "GOTO", "JSR")) or op[0] in {
                "RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH"
            } for op in code[:-1])):
        raise ValueError("incomplete or conditional property initialization")
    i = code.index(target)
    create = ("INVOKESTATIC", BOOL, "create", f"(Ljava/lang/String;)L{BOOL};")
    if i < 3 or code[i - 1] != create or len(code[i - 2]) != 2 or code[i - 2][0] != "STRING" or not NAME.fullmatch(code[i - 2][1]):
        raise ValueError("expected one literal BooleanProperty key")
    return code[i - 2][1]


def fall(owner, parent, body, methods):
    if len(body) < 10 or body[0] != ("INSTANCE",) or body[-1] != ("RETURN",):
        raise ValueError("incomplete block landing override")
    through_parent = ("INVOKESPECIAL", parent, "fallOn", FALL)
    if body[1:7] == FORWARD and body[8:] == [("FMUL",), through_parent, ("RETURN",)]:
        return dict(operation=STATE_OP, distance=scale(body[7]), damage=1.0, superclass=parent)
    if body[1:3] == FORWARD[4:]:
        values = damage(body[1:-1])
        return dict(operation=DAMAGE_OP, distance=1.0, **values)
    if body[1:4] == LOAD_STATE:
        i = 4
    elif body[1] == ("LOAD", "2"):
        i = 2
    else:
        raise ValueError("unrecognized state selector")
    fallback = len(body) - 8
    if (body[i + 1:i + 4] != READ_BOOL or body[i + 4] != ("IFEQ", str(fallback - 1))
            or body[-9:] != [("GOTO", str(len(body) - 2)), *FORWARD, through_parent, ("RETURN",)]):
        raise ValueError("review conditional fall and unchanged superclass fallback")
    selector = property_name(owner, body[i], methods)
    value = damage(body[i + 5:-9])
    if "damage" not in value:
        raise ValueError("review a computed state-specific multiplier")
    return dict(operation=STATE_OP, distance=1.0, **value, state={selector: True}, superclass=parent)


def inspect(methods, versioned=()):
    parents = {owner: parent for owner, method, parent in methods if method == "<type>"}
    for (owner, name, desc), body in sorted(methods.items()):
        parent = parents.get(owner)
        if OVERRIDES.get(name) != desc or parent not in PARENTS:
            continue
        site = f"{owner}.{name}{desc}"
        if owner in versioned:
            yield site, dict(review="version-specific override")
            continue
        if name != "fallOn":
            yield site, dict(review="Rebound is separate. Review sneak suppression and both entity classes.")
            continue
        try:
            row = fall(owner, parent, body, methods)
        except ValueError as error:
            yield site, dict(review=str(error))
        else:
            fingerprint = hashlib.sha256(json.dumps(body, separators=(",", ":")).encode()).hexdigest()
            yield site, dict(method_sha256=fingerprint, **row)


def scan(jar, expected=None):
    reader = Registrations()
    reader.markers = tuple(desc.encode() for desc in OVERRIDES.values())
    versioned = set()

    def visit(kind, name, raw):
        if kind == "class" and (match := re.fullmatch(r"META-INF/versions/[0-9]+/(.+)\.class", name)):
            versioned.add(match[1])
        reader(kind, name, raw)

    release = Release(jar, visit, normalize=False)
    if expected is not None and release.sha256 != expected:
        raise ValueError("release changed during landing analysis")
    methods = next(method_groups([reader], "--tables"))
    return dict(sha256=release.sha256, overrides=dict(inspect(methods, versioned)))


def plan(events, report):
    sites = Counter(port_actions.key(h) for h in events["hooks"] if h["kind"] == "override")
    for site, hook in events.get("triage", {}).items():
        targets = TARGETS.intersection(hook["targets"])
        if not targets:
            continue
        row = {key: hook[key] for key in ("activity", "evidence", "targets")}
        if hook["activity"] in ("client_only", "disabled", "ambiguous"):
            yield site, dict(row, status="not_selected")
            continue
        if len(targets) != 1 or sites[site] != 1 or hook["kinds"] != ["override"] or hook.get("sdk_review"):
            yield site, dict(row, status="review", reason="ambiguous landing override")
            continue
        proof = report["overrides"].get(site, {"review": "unobserved implementation"})
        action = events.get("actions", {}).get(site, {}) if hook["evidence"] != "stale" else {}
        candidate = dict(row, **proof, status="review" if "review" in proof else "source_only",
                         gap=action.get("mechanic"), checks=action.get("scenarios", []))
        field = proof.get("damage_field")
        if source := hook.get("settings_reads", {}).get(field):
            # A module's setting defaults and overlap flags do not decide whether the block is registered.
            candidate["setting_source"] = source
        yield site, candidate


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--check", type=Path, help="compare the local static landing receipt")
    args = parser.parse_args()
    try:
        result = scan(args.jar)
        if args.check:
            expected, _ = decode(safe_path(args.check).read_bytes(), args.check)
            if (not any("operation" in x for x in result["overrides"].values())
                    or json.dumps(result, sort_keys=True) != json.dumps(expected, sort_keys=True)):
                raise ValueError("review changed landing evidence")
            print(f"{sum('operation' in x for x in result['overrides'].values())} static landing contracts verified")
        else:
            print(json.dumps(result, indent=2))
    except (ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
