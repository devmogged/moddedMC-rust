"""Synthetic classes exercise the same two bounded readers as a real release."""

import copy
import io
import json
import unittest
import zipfile
from contextlib import redirect_stdout

import port_goal_operands as operands
from port_goal_bindings import GOAL
from port_test_fixture import JavaFixture

MOB = "demo/Actor"
OUTER = MOB + "$1"
BASE = "demo/Phase"
DESC = "(Ldemo/Actor;IDIZ)V"
CAPTURED = "(Ldemo/Actor;Ldemo/Actor;IDIZ)V"


class OperandTests(unittest.TestCase):
    def setUp(self):
        self.row = dict(constructor=OUTER, priority=2, selector="goals",
                        literal=dict(descriptor=CAPTURED, arguments=["THIS", "INT 3", "DOUBLE 2.5", "INT 42", "INT 1"],
                                     sha256="a"*64, parents={BASE: "b"*64}))
        self.child = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", OUTER, "this$0", "Ldemo/Actor;"),
                      ("LOAD", "0"), ("LOAD", "2"), ("LOAD", "3"), ("LOAD", "4"), ("LOAD", "6"), ("LOAD", "7"),
                      ("INVOKESPECIAL", BASE, "<init>", DESC), ("RETURN",)]
        self.body = [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", GOAL, "<init>", "()V"),
                     ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", BASE, "actor", "Ldemo/Actor;"),
                     ("LOAD", "0"), ("LOAD", "2"), ("PUTFIELD", BASE, "state", "I"),
                     ("LOAD", "0"), ("LOAD", "3"), ("PUTFIELD", BASE, "range", "D"),
                     ("LOAD", "0"), ("LOAD", "5"), ("PUTFIELD", BASE, "duration", "I"),
                     ("LOAD", "0"), ("LOAD", "6"), ("PUTFIELD", BASE, "active", "Z"), ("RETURN",)]

    def read(self, *, child=None, body=None, parent=BASE):
        tables = {(OUTER, "<init>", CAPTURED): self.child if child is None else child,
                  (BASE, "<init>", DESC): self.body if body is None else body}
        classes = {MOB: [self.row, dict(self.row, sdk={"native": "alreadyBound"}), {"review": "indirect"}]}
        saved = copy.deepcopy(classes)
        site, = operands.review(classes, tables, {OUTER: parent, BASE: GOAL})
        self.assertEqual(classes, saved)
        self.assertNotIn("sdk", site)
        return site

    def test_owner_filter_does_not_join_similarly_named_classes(self):
        classes = {MOB: [self.row], "other/Actor": [{"review": "not the requested entity"}]}
        self.assertEqual(operands.select_owner(classes, MOB), {MOB: [self.row]})
        self.assertEqual(operands.select_owner(classes, None), classes)
        for key in ("Actor", "demo.Actor", "demo/actor", ""):
            with self.assertRaisesRegex(ValueError, "exact owner"):
                operands.select_owner(classes, key)

    def test_bad_literals_or_flag_calls_block_the_whole_trace(self):
        flag = GOAL + "$Flag"
        extra = [("LOAD", "0"), ("GETSTATIC", flag, "LOOK", f"L{flag};"),
                 ("INVOKESTATIC", "java/util/EnumSet", "of", "(Ljava/lang/Enum;)Ljava/util/EnumSet;"),
                 ("INVOKEVIRTUAL", BASE, "setFlags", "(Ljava/util/EnumSet;)V")]
        self.assertEqual(self.read(body=self.body[:6] + extra + self.body[6:])["assignment"]["controls"], ["LOOK"])
        self.assertIn("unresolved", self.read(body=self.body[:6] + extra * 2 + self.body[6:]))
        extra[1] = ("GETSTATIC", flag, "UNKNOWN", f"L{flag};")
        self.assertIn("unresolved", self.read(body=self.body[:6] + extra + self.body[6:]))
        for tag in ("DOUBLE NaN", "DOUBLE inf", "DOUBLE ?", "INT 2"):
            self.row["literal"]["arguments"][2] = tag
            self.assertIn("unresolved", self.read())

    def test_exact_capture_wide_slots_and_parent_digest(self):
        evidence = self.read()["assignment"]
        self.assertEqual((evidence["owner"], evidence["descriptor"], evidence["sha256"]), (BASE, DESC, "b"*64))
        self.assertEqual(evidence["fields"], dict(actor="THIS", state="INT 3", range="DOUBLE 2.5",
                                                  duration="INT 42", active="INT 1"))

    def test_store_order_is_independent_but_uses_exact_slots_and_a_bijection(self):
        # JVM slots 3/4 hold the double; neither store order nor operand index
        # alone can distinguish the subsequent int from the earlier one.
        shuffled = self.body[:3] + self.body[15:18] + self.body[12:15] + self.body[3:12] + self.body[18:]
        self.assertEqual(self.read(body=shuffled)["assignment"], self.read()["assignment"])
        self.assertIn("unresolved", self.read(body=shuffled[:3] + shuffled[6:]))
        shuffled[7] = ("LOAD", "2")
        self.assertIn("unresolved", self.read(body=shuffled))

    def test_outer_store_can_be_elided_but_must_not_redirect_to_the_outer_slot(self):
        no_store = self.child[:1] + self.child[4:]
        self.assertEqual(self.read(child=no_store)["assignment"], self.read()["assignment"])
        fake_check = [("DUP",), ("INVOKESTATIC", "demo/Other", "requireNonNull",
                                  "(Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",)]
        self.assertIn("unresolved", self.read(child=self.child[:3] + fake_check + self.child[3:]))
        no_store[2] = ("LOAD", "1")
        self.assertIn("unresolved", self.read(child=no_store))

    def test_no_guess_for_missing_parent_alias_overload_or_reordered_forwarding(self):
        self.assertIn("unresolved", self.read(parent="demo/Other"))
        for i, op in [(3, ("PUTFIELD", OUTER, "other", "Ldemo/Actor;")), (6, ("LOAD", "6")),
                      (8, ("LOAD", "5")), (10, ("INVOKESPECIAL", BASE, "<init>", "(Ldemo/Actor;IDII)V"))]:
            with self.subTest(index=i):
                self.assertNotIn("assignment", self.read(child=self.child[:i] + [op] + self.child[i+1:]))
        self.row["literal"].pop("parents")
        self.assertIn("unresolved", self.read())

    def test_incomplete_dynamic_or_duplicate_assignment_is_never_partial_evidence(self):
        for i, op in [(0, ("STATIC",)), (2, ("INVOKESPECIAL", "demo/Other", "<init>", "()V")),
                      (4, ("LOAD", "2")), (7, ("GETSTATIC", BASE, "config", "I")),
                      (10, ("IFNE", "13")), (13, ("LOAD", "4")), (14, ("PUTFIELD", BASE, "state", "I")),
                      (14, ("PUTFIELD", BASE, "duration", "D")), (17, ("PUTFIELD", MOB, "active", "Z"))]:
            with self.subTest(index=i):
                self.assertNotIn("assignment", self.read(body=self.body[:i] + [op] + self.body[i+1:]))
        self.assertIn("unresolved", self.read(body=self.body[:-1]))
        self.row["literal"]["arguments"][-1] = "INT 2"
        self.assertIn("unresolved", self.read())


class ReleaseTests(JavaFixture):
    def test_review_direct_and_anonymous_ctors_without_loading_mod_or_binding_goals(self):
        self.compile_fixture({
            GOAL: """import java.util.EnumSet;
                public class Goal {
                    public enum Flag { MOVE, LOOK }
                    public void setFlags(EnumSet<Flag> flags) {}
                }""",
            GOAL + "Selector": "public class GoalSelector { public void addGoal(int n, Goal goal) {} }",
            MOB: """import net.minecraft.world.entity.ai.goal.*;
                import java.util.EnumSet;
                class Actor {
                    static { if (true) throw new AssertionError(); }
                    GoalSelector goalSelector;
                    void registerGoals() {
                        goalSelector.addGoal(1, new Phase(this, 3, 2.5, 42, true));
                        goalSelector.addGoal(2, new Phase(this, 4, 5.5, 25, false) {
                            Actor outer() { return Actor.this; }
                        });
                        goalSelector.addGoal(3, new Derived(this, 11));
                    }
                }
                class Phase extends Goal {
                    Actor actor; int state, duration; double range; boolean active;
                    Phase(Actor who, int first, double radius, int frames, boolean enabled) {
                        active = enabled;
                        duration = frames;
                        actor = who;
                        setFlags(EnumSet.of(Flag.MOVE, Flag.LOOK));
                        state = first; range = radius;
                    }
                }
                class Derived extends Goal {
                    Actor actor; int computed;
                    Derived(Actor who, int n) { actor = who; computed = n + 1; }
                }""",
        })
        jar = self.root / "demo.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, path.relative_to(self.root))
        with redirect_stdout(io.StringIO()) as capture:
            operands.main([str(jar), "--owner", MOB])
        report = json.loads(capture.getvalue())
        self.assertTrue(report["review_only"])
        self.assertEqual((report["literals"], report["mapped"]), (3, 2))
        direct, inherited, dynamic = report["sites"]
        self.assertEqual(direct["assignment"]["controls"], ["MOVE", "LOOK"])
        self.assertEqual(direct["assignment"]["fields"]["duration"], "INT 42")
        self.assertEqual(inherited["assignment"]["fields"]["duration"], "INT 25")
        self.assertEqual(inherited["assignment"]["sha256"], direct["sha256"])
        self.assertIn("unresolved", dynamic)


if __name__ == "__main__":
    unittest.main()
