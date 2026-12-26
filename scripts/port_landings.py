"""Recognize exact Minecraft block landing overrides without running the release."""

import argparse
import hashlib
import json
import math
import re
from collections import Counter
from pathlib import Path

import port_actions
from port_classfile import class_members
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


VEC = MC + "world/phys/Vec3"
LIVING = MC + "world/entity/LivingEntity"
HELPER = f"(L{ENTITY};)V"
DIRECTIONAL = MC + "world/level/block/DirectionalBlock"
REBOUND_PARENTS = {*PARENTS, DIRECTIONAL}
SUPPRESS = ("INVOKEVIRTUAL", ENTITY, "isSuppressingBounce", "()Z")
METHOD_NAMES = {"m_5548_": "updateEntityAfterFallOn", "m_142072_": "fallOn"}
ALIASES = {
    (ENTITY, "m_20162_"): "isSuppressingBounce",
    (ENTITY, "m_20184_"): "getDeltaMovement",
    (ENTITY, "m_20334_"): "setDeltaMovement",
    (ENTITY, "m_142535_"): "causeFallDamage",
    (LEVEL, "m_269111_"): "damageSources",
    (SOURCES, "m_268989_"): "fall",
    (VEC, "f_82479_"): "x", (VEC, "f_82480_"): "y", (VEC, "f_82481_"): "z",
    **{(parent, raw): name for parent in REBOUND_PARENTS for raw, name in METHOD_NAMES.items()},
}


def rebound_ops(body):
    for op in body:
        if len(op) == 4 and op[0] in ("GETFIELD", "INVOKEVIRTUAL", "INVOKESPECIAL"):
            yield (*op[:2], ALIASES.get(op[1:3], op[2]), op[3])
        else:
            yield op


def movement(body, start, entity):
    """Prove that only downward Y changes, preserving both horizontal fields."""
    load = lambda local: ("LOAD", local)
    field = lambda axis: ("GETFIELD", VEC, axis, "D")
    end = start + 27
    for scaled in (False, True):
        ret = end + 2 * scaled - 1
        code = body[start:ret + 1]
        if len(code) != 27 + 2 * scaled or code[-1] != ("RETURN",):
            continue
        if any(len(code[i]) != 2 for i in (2, 14)):
            continue
        velocity, factor = code[2][1], code[14][1]
        if not velocity.isdecimal() or not factor.isdecimal() or len({entity, velocity, factor}) != 3:
            continue
        prefix = [load(entity), ("INVOKEVIRTUAL", ENTITY, "getDeltaMovement", f"()L{VEC};"),
                  ("STORE", velocity), load(velocity), field("y"), ("DOUBLE", "0.0"), ("DCMPG",),
                  ("IFGE", str(ret - 1)), load(entity), ("INSTANCEOF", LIVING),
                  ("IFEQ", str(start + 12)), code[11], ("GOTO", str(start + 13)),
                  code[13], ("STORE", factor), load(entity), load(velocity), field("x"),
                  load(velocity), field("y"), ("DNEG",)]
        if code[:21] != prefix:
            continue
        common = 1.0
        rest = code[21:]
        if scaled:
            if rest[1] != ("DMUL",) or len(rest[0]) != 2 or rest[0][0] != "DOUBLE":
                continue
            common = scale(("FLOAT", rest[0][1]))
            rest = rest[2:]
        if rest != [load(factor), ("DMUL",), load(velocity), field("z"),
                    ("INVOKEVIRTUAL", ENTITY, "setDeltaMovement", "(DDD)V"), ("RETURN",)]:
            continue
        if any(len(code[i]) != 2 or code[i][0] != "DOUBLE" for i in (11, 13)):
            continue
        living, nonliving = (scale(("FLOAT", code[i][1])) for i in (11, 13))
        return common * living, common * nonliving, ret
    raise ValueError("unsupported negative-Y velocity branch")


def prove_rebound(owner, parent, body, methods):
    body = list(rebound_ops(body))
    if (parent not in REBOUND_PARENTS or not body or body[0] != ("INSTANCE",)
            or any(op[0] in ("SWITCH", "TABLESWITCH", "LOOKUPSWITCH", "JSR", "RET") for op in body)):
        raise ValueError("unrecognized block rebound control flow")
    super_call = ("INVOKESPECIAL", parent, "updateEntityAfterFallOn", REBOUND)
    gates = [i for i in range(1, len(body) - 8) if body[i:i + 7] ==
             [("LOAD", "2"), SUPPRESS, ("IFEQ", str(i + 7)),
              ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), super_call]]
    if len(gates) != 1:
        raise ValueError("expected one recognized vanilla sneak fallback")
    i = gates[0]
    if body[i + 7] == ("RETURN",):
        living, nonliving, end = movement(body, i + 8, "2")
        # Another policy (such as boarding a seat) may bypass this entire
        # fallback. It must not enter the middle with an unproven operand stack.
        for at, op in enumerate(body):
            if i <= at <= end or not op[0].startswith(("IF", "GOTO")):
                continue
            if len(op) != 2 or not op[1].isdecimal() or i < int(op[1]) + 1 <= end:
                raise ValueError("an unreviewed branch enters the rebound fallback")
        return dict(living=living, nonliving=nonliving, fallback_only=i != 1 or end != len(body) - 1)
    if (i != 1 or len(body) != 13 or body[8:11] != [("GOTO", "11"), ("LOAD", "0"), ("LOAD", "2")]
            or body[12] != ("RETURN",)):
        raise ValueError("unsupported rebound helper dispatch")
    call = body[11]
    if len(call) != 4 or call[:2] != ("INVOKEVIRTUAL", owner) or call[3] != HELPER:
        raise ValueError("expected a same-owner rebound helper")
    if (owner, "<private>", call[2] + HELPER) not in methods:
        raise ValueError("the rebound helper can be overridden")
    helper = list(rebound_ops(methods.get(call[1:], ())))
    if not helper or helper[0] != ("INSTANCE",):
        raise ValueError("missing instance rebound helper")
    living, nonliving, end = movement(helper, 1, "1")
    if end != len(helper) - 1:
        raise ValueError("unobserved helper tail")
    return dict(living=living, nonliving=nonliving, fallback_only=False)


def profile_fall(owner, parent, body, methods):
    body = list(rebound_ops(body))
    super_call = ("INVOKESPECIAL", parent, "fallOn", FALL)
    if (len(body) == 21 and body[:4] == [("INSTANCE",), ("LOAD", "4"), SUPPRESS, ("IFEQ", "11")]
            and body[4:12] == [*FORWARD, super_call, ("GOTO", "19")] and body[-1] == ("RETURN",)):
        row = damage(body[12:-1])
        if "damage" not in row:
            raise ValueError("unknown multiplier in sneak-gated cushioning")
        return dict(distance=1.0, damage=row["damage"], sneak_fallback=True)
    row = fall(owner, parent, body, methods)
    if "state" in row or "damage" not in row or row["operation"] != STATE_OP:
        raise ValueError("review the separate fall-damage contract")
    return dict(distance=row["distance"], damage=row["damage"], sneak_fallback=False)


class ReboundOwner(Registrations):
    markers = (REBOUND.encode(),)

    def __init__(self, owner):
        super().__init__()
        self.owner = owner

    def wants_release_member(self, kind, name):
        return kind == "class" and name == self.owner + ".class"

    def __call__(self, kind, name, raw):
        if self.wants_release_member(kind, name):
            if self.classes:
                raise ValueError("duplicate rebound owner")
            super().__call__(kind, name, raw)


def rebound_profile(jar, owner):
    # A concrete reviewed visitor can skip all other verified warm members.
    reader = ReboundOwner(owner)
    release = Release(jar, reader, normalize=False)
    if not reader.classes or owner in class_members(release.hashes).numeric_shadows:
        raise ValueError("missing or version-dependent rebound owner")
    methods = next(method_groups([reader], "--typed-tables", "--private-members"))
    parents = [parent for found, method, parent in methods if found == owner and method == "<type>"]
    if len(parents) != 1 or parents[0] not in REBOUND_PARENTS:
        raise ValueError("expected an observed vanilla-derived block")
    parent, = parents
    results = {}
    for (found, name, desc), code in methods.items():
        name = METHOD_NAMES.get(name, name)
        if found != owner or OVERRIDES.get(name) != desc:
            continue
        if name in results:
            raise ValueError("ambiguous block landing override")
        results[name] = (prove_rebound(owner, parent, code, methods) if name == "updateEntityAfterFallOn"
                         else profile_fall(owner, parent, code, methods))
    if results.keys() != OVERRIDES.keys():
        raise ValueError("the release does not prove both parts of the landing profile")
    return release.sha256, results["fallOn"], results["updateEntityAfterFallOn"]


def rebound_rust(jar, owner):
    digest, impact, bounce = rebound_profile(jar, owner)
    guard = ("This is only the fallback; custom admission remains owned by the mod."
             if bounce["fallback_only"] else "The matching native bounce API preserves the sneak fallback.")
    if impact["sneak_fallback"]:
        fall_comment = "Use the bounce-aware block damage multiplier so sneaking falls back to vanilla."
    else:
        fall_comment = "Apply this distance and damage pair to the actual placed states."
    return (
        f"// Generated by scripts/port_landings.py --profile {owner}.\n"
        f"// Release SHA-256: {digest}\n"
        f"// {guard}\n"
        f"pub(crate) const REBOUND: (f64, f64) = ({bounce['living']!r}, {bounce['nonliving']!r});\n"
        f"// {fall_comment}\n"
        f"pub(crate) const FALL: (f32, f32) = ({impact['distance']!r}, {impact['damage']!r});\n"
    )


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
    release = Release(jar, reader, normalize=False)
    versioned = class_members(release.hashes).numeric_shadows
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
    parser.add_argument("--profile", help="emit a native landing profile from this exact registered Java class")
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--check", type=Path, help="compare the static receipt or generated Rust module")
    output.add_argument("--write", type=Path, help="write the selected native landing profile")
    args = parser.parse_args()
    try:
        if args.profile:
            if not re.fullmatch(r"[A-Za-z0-9_$/]+", args.profile):
                raise ValueError("use the JVM internal class name")
            rust = rebound_rust(args.jar, args.profile)
            if args.write:
                safe_path(args.write).write_text(rust, encoding="utf-8", newline="\n")
            elif args.check:
                if safe_path(args.check).read_text(encoding="utf-8") != rust:
                    raise ValueError("generated landing profile differs")
            else:
                print(rust, end="")
            return
        if args.write:
            raise ValueError("--write requires a selected native profile")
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
