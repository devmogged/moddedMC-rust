"""Source evidence for landing effects, not permission to infer native gameplay."""

import unittest

import port_landings as land

OWNER = "demo/Block"
BASE = land.PARENTS[0]
SITE = f"{OWNER}.fallOn{land.FALL}"
TARGET = f"{BASE}.fallOn{land.FALL}"
SUPER = ("INVOKESPECIAL", BASE, "fallOn", land.FALL)
FIELD = ("GETSTATIC", OWNER, "CUSHION", f"L{land.BOOL};")
CREATE = ("INVOKESTATIC", land.BOOL, "create", f"(Ljava/lang/String;)L{land.BOOL};")
CONFIG = ("GETSTATIC", "demo/LandingSettings", "dampening", "D")
DISTANCE = [("INSTANCE",), *land.FORWARD, ("FLOAT", "0.5"), ("FMUL",), SUPER, ("RETURN",)]


def hurt(multiplier, slot="1"):
    return [*land.FORWARD[4:], *multiplier, ("LOAD", slot),
            ("INVOKEVIRTUAL", land.LEVEL if slot == "1" else land.ENTITY, "damageSources", f"()L{land.SOURCES};"),
            *land.DAMAGE_END]


def gated():
    return [("INSTANCE",), *land.LOAD_STATE, FIELD, *land.READ_BOOL, ("IFEQ", "17"),
            *hurt([("FLOAT", "0.2")]), ("GOTO", "24"), *land.FORWARD, SUPER, ("RETURN",)]


def methods(code):
    return {
        (OWNER, "<type>", BASE): [],
        (OWNER, "<fields>", "-"): [("STATIC", *FIELD[2:])],
        (OWNER, "<clinit>", "()V"): [("STATIC",), ("STRING", "filled"), CREATE, ("PUTSTATIC", *FIELD[1:]), ("RETURN",)],
        (OWNER, "fallOn", land.FALL): code,
    }


class BlockLandingTest(unittest.TestCase):
    def test_distance_and_damage_have_different_receipts(self):
        bodies = [(DISTANCE, dict(operation=land.STATE_OP, distance=0.5, damage=1.0, superclass=BASE)),
                  ([("INSTANCE",), *hurt([("FLOAT", "0.5")]), ("RETURN",)],
                   dict(operation=land.DAMAGE_OP, distance=1.0, damage=0.5)),
                  ([("INSTANCE",), *hurt([CONFIG, ("D2F",)], "4"), ("RETURN",)],
                   dict(operation=land.DAMAGE_OP, distance=1.0, damage_field="demo/LandingSettings.dampening:D"))]
        for code, expected in bodies:
            with self.subTest(expected=expected):
                evidence, = dict(land.inspect(methods(code))).values()
                self.assertEqual(len(evidence.pop("method_sha256")), 64)
                self.assertEqual(evidence, expected)

    def test_gated_route_resolves_literal_property_and_keeps_superclass(self):
        code = gated()
        evidence = land.fall(OWNER, BASE, code, methods(code))
        self.assertEqual(evidence, dict(operation=land.STATE_OP, distance=1.0, damage=0.2,
                                        state={"filled": True}, superclass=BASE))
        # The same proof works on the block state parameter, depending on the implementation.
        direct = [code[0], ("LOAD", "2"), *code[4:]]
        direct[6] = ("IFEQ", "15")
        direct[15] = ("GOTO", "22")
        self.assertEqual(land.fall(OWNER, BASE, direct, methods(direct)), evidence)

    def test_decline_ambiguous_control_flow_and_property_identity(self):
        code = gated()
        for index, op in ((1, ("LOAD", "4")), (8, ("IFNE", "17")), (8, ("IFEQ", "18")),
                          (10, ("LOAD", "2")), (11, ("FLOAT", "NaN")), (16, ("NOP",)),
                          (17, ("GOTO", "25")), (23, ("LOAD", "2")),
                          (24, ("INVOKESPECIAL", land.PARENTS[1], "fallOn", land.FALL))):
            mutated = [*code[:index], op, *code[index+1:]]
            with self.subTest(op=op):
                self.assertIn("review", dict(land.inspect(methods(mutated)))[SITE])
        for target, value in (
                ((OWNER, "<fields>", "-"), [("MUTABLE", *FIELD[2:])]),
                ((OWNER, "<clinit>", "()V"),
                 [("STATIC",), ("IFEQ", "4"), ("STRING", "filled"), CREATE, ("PUTSTATIC", *FIELD[1:]), ("RETURN",)]),
                ((OWNER, "<clinit>", "()V"),
                 [("STATIC",), ("STRING", "bad=true"), CREATE, ("PUTSTATIC", *FIELD[1:]), ("RETURN",)])):
            with self.subTest(field=target):
                declarations = methods(code)
                declarations[target] = value
                self.assertIn("review", dict(land.inspect(declarations))[SITE])
        self.assertIn("review", dict(land.inspect(methods(code), {OWNER}))[SITE])
        foreign = {(OWNER, "<type>", "demo/Unrelated"): [], (OWNER, "fallOn", land.FALL): code}
        self.assertEqual(dict(land.inspect(foreign)), {})

    def test_rebound_is_never_credited_as_landing_damage(self):
        models = {(OWNER, "<type>", BASE): [],
                  (OWNER, "updateEntityAfterFallOn", land.REBOUND): [("INSTANCE",), ("RETURN",)]}
        row, = dict(land.inspect(models)).values()
        self.assertIn("Rebound is separate", row["review"])
        self.assertNotIn("operation", row)

    def test_exact_rebound_resolves_only_the_declared_private_helper(self):
        vec = "net/minecraft/world/phys/Vec3"
        living = "net/minecraft/world/entity/LivingEntity"
        helper = "(Lnet/minecraft/world/entity/Entity;)V"
        rebound = [("INSTANCE",), ("LOAD", "2"),
                   ("INVOKEVIRTUAL", land.ENTITY, "isSuppressingBounce", "()Z"),
                   ("IFEQ", "8"), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                   ("INVOKESPECIAL", BASE, "updateEntityAfterFallOn", land.REBOUND),
                   ("GOTO", "11"), ("LOAD", "0"), ("LOAD", "2"),
                   ("INVOKEVIRTUAL", OWNER, "bounce", helper), ("RETURN",)]
        velocity = [("INSTANCE",), ("LOAD", "1"),
                    ("INVOKEVIRTUAL", land.ENTITY, "getDeltaMovement", f"()L{vec};"),
                    ("STORE", "2"), ("LOAD", "2"), ("GETFIELD", vec, "y", "D"),
                    ("DOUBLE", "0.0"), ("DCMPG",), ("IFGE", "28"),
                    ("LOAD", "1"), ("INSTANCEOF", living), ("IFEQ", "13"),
                    ("DOUBLE", "1.0"), ("GOTO", "14"), ("DOUBLE", "0.8"),
                    ("STORE", "3"), ("LOAD", "1"), ("LOAD", "2"),
                    ("GETFIELD", vec, "x", "D"), ("LOAD", "2"),
                    ("GETFIELD", vec, "y", "D"), ("DNEG",), ("DOUBLE", "0.6600000262260437"),
                    ("DMUL",), ("LOAD", "3"), ("DMUL",), ("LOAD", "2"),
                    ("GETFIELD", vec, "z", "D"),
                    ("INVOKEVIRTUAL", land.ENTITY, "setDeltaMovement", "(DDD)V"), ("RETURN",)]
        decl = {(OWNER, "<private>", "bounce" + helper): [], (OWNER, "bounce", helper): velocity}
        base = 0.6600000262260437
        self.assertEqual(land.prove_rebound(OWNER, BASE, rebound, decl),
                         dict(living=base, nonliving=base * 0.8, fallback_only=False))
        for i, wrong in ((10, ("INSTANCEOF", "net/minecraft/world/entity/item/ItemEntity")),
                         (11, ("IFEQ", "12")),
                         (18, ("GETFIELD", vec, "z", "D")),
                         (21, ("FNEG",))):
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                changed = [*velocity[:i], wrong, *velocity[i + 1:]]
                land.prove_rebound(OWNER, BASE, rebound, {**decl, (OWNER, "bounce", helper): changed})
        with self.assertRaises(ValueError):
            land.prove_rebound(OWNER, BASE, rebound, {(OWNER, "bounce", helper): velocity})

    def test_source_only_links_and_disabled_client_ambiguous_unobserved(self):
        decl = dict(owner=OWNER, method="fallOn" + land.FALL, kind="override")
        triage = dict(activity="unknown", evidence="unobserved", targets=[TARGET], kinds=["override"])
        events = dict(hooks=[decl], triage={SITE: triage})
        report = dict(overrides=dict(land.inspect(methods(DISTANCE))))
        read = lambda: dict(land.plan(events, report))[SITE]
        row = read()
        self.assertEqual((row["status"], row["activity"], row["evidence"], row["checks"]),
                         ("source_only", "unknown", "unobserved", []))
        events["actions"] = {SITE: dict(scenarios=["landing-control"], mechanic={"checked": False})}
        triage["evidence"] = "linked"
        self.assertEqual(read()["checks"], ["landing-control"])
        triage["evidence"] = "stale"
        self.assertEqual(read()["checks"], [])
        for activity in ("disabled", "client_only", "ambiguous"):
            triage["activity"] = activity
            self.assertEqual((read()["activity"], read()["status"]), (activity, "not_selected"))
            self.assertNotIn("operation", read())
        triage["activity"] = "unknown"
        for bad in ([decl, decl], [{**decl, "kind": "mixin"}]):
            events["hooks"] = bad
            self.assertEqual(read()["status"], "review")
            self.assertNotIn("operation", read())
        events["hooks"] = [decl]
        triage["targets"] = [TARGET, land.PARENTS[1] + ".fallOn" + land.FALL]
        self.assertEqual(read()["status"], "review")
