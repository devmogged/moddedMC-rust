"""Real javac fixtures for branch-sensitive motion matching and helper updates."""

import io
import json
import unittest
import zipfile
from contextlib import redirect_stdout

import port_checks
import port_goals
import port_motion
import port_motion_checks
import port_native
import port_plan
from port_classfile import IndexedReleaseHashes
from port_test_fixture import JavaFixture
from test_port_eggs import SOURCES_WITH_EGGS as BASE
from test_port_entities import ENTITY

FINCH = """import net.minecraft.world.entity.animal.WaterAnimal;
        import net.minecraft.world.phys.Vec3;
        class Finch extends WaterAnimal {
            Finch(EntityType type, Level level) {
                moveControl = new Fins(this, 1.25f, 12f);
            }
            public void travel(Vec3 input) {
                if (isEffectiveAi() && isInWater()) {
                    moveRelative(getSpeed(), input);
                    move(MoverType.SELF, getDeltaMovement());
                    setDeltaMovement(getDeltaMovement().scale(0.875));
                    if (getTarget() == null)
                        setDeltaMovement(getDeltaMovement().add(0, -0.02, 0));
                } else {
                    super.travel(input);
                }
            }
"""

SOURCES = {
    **BASE,
    ENTITY + "MoverType": "public enum MoverType { SELF }",
    ENTITY + "ai/control/MoveControl": "public class MoveControl {}",
    ENTITY + "PathfinderMob": "public class PathfinderMob extends Mob {}",
    ENTITY + "LivingEntity": "public class LivingEntity {}",
    port_motion.VEC: """public class Vec3 {
        public Vec3 scale(double n) { return this; }
        public Vec3 add(double x, double y, double z) { return this; }
    }""",
    ENTITY + "animal/WaterAnimal": """import net.minecraft.world.entity.*;
        import net.minecraft.world.phys.Vec3;
        public class WaterAnimal extends PathfinderMob {
            protected net.minecraft.world.entity.ai.control.MoveControl moveControl;
            public void travel(Vec3 input) {}
            public boolean isEffectiveAi() { return true; }
            public boolean isInWater() { return true; }
            public void moveRelative(float speed, Vec3 input) {}
            public float getSpeed() { return 1; }
            public Vec3 getDeltaMovement() { return null; }
            public void setDeltaMovement(Vec3 v) {}
            public void move(MoverType mover, Vec3 v) {}
            public LivingEntity getTarget() { return null; }
        }""",
    "demo/Fins": """import net.minecraft.world.entity.PathfinderMob;
        class Fins extends net.minecraft.world.entity.ai.control.MoveControl {
            Fins(PathfinderMob m, float speed, float yaw) {}
        }""",
    "demo/Release": BASE["demo/Release"].replace(
        "class Finch extends Mob {\n            Finch(EntityType type, Level level) {}", FINCH),
}


class ShadowedMotionTest(unittest.TestCase):
    def test_exact_travel_and_controller_versioned_owners_require_review(self):
        def methods(owner, helper):
            motion = port_motion
            entity, vector = motion.ENTITY, motion.VECTOR
            load, input_ = motion.LOAD, motion.INPUT

            def call(name, descriptor, target=owner):
                return ("INVOKEVIRTUAL", target, name, descriptor)

            movement = call("getDeltaMovement", "()" + vector)
            update = call("setDeltaMovement", motion.TRAVEL)
            fallback = ("IFEQ", "34")
            body = [
                ("INSTANCE",), load, call("isEffectiveAi", "()Z"), fallback,
                load, call("isInWater", "()Z"), fallback,
                load, load, call("getSpeed", "()F"), input_,
                call("moveRelative", f"(F{vector})V"), load,
                ("GETSTATIC", motion.MOVER, "SELF", f"L{motion.MOVER};"), load,
                movement, call("move", f"(L{motion.MOVER};{vector})V"),
                load, load, movement, ("DOUBLE", "0.9"),
                call("scale", f"(D){vector}", motion.VEC), update,
                load, call("getTarget", f"()L{entity}LivingEntity;"), ("IFNONNULL", "37"),
                load, load, movement, motion.ZERO, ("DOUBLE", "-0.1"), motion.ZERO,
                call("add", f"(DDD){vector}", motion.VEC), update, ("GOTO", "37"),
                load, input_, ("INVOKESPECIAL", entity + "animal/WaterAnimal", "travel", motion.TRAVEL),
                ("RETURN",),
            ]
            init = [
                ("ALOAD_0",), ("NEW", helper), ("DUP",), ("ALOAD_0",), ("FLOAT", "1.25"),
                ("INVOKESPECIAL", helper, "<init>", motion.MOVEMENT + "F)V"),
                ("PUTFIELD", owner, "moveControl", motion.CONTROL), ("RETURN",),
            ]
            return {(owner, "travel", motion.TRAVEL): body, (owner, "<init>", "()V"): init}

        owners = {"demo:finch": ("demo/Finch", "demo/Fins"), "demo:other": ("demo/Other", "demo/OtherFins")}
        rows, species, hashes, controllers = {}, {}, {}, {}
        for kind, (owner, helper) in owners.items():
            rows.update(methods(owner, helper))
            species[kind] = {"class": owner}
            hashes["class", owner + ".class"] = "a" * 64
            hashes["class", helper + ".class"] = "b" * 64
            controllers[helper] = {"sha256": "b" * 64, "default_yaw": 12.0}
        # The existing parser is direct-owner only; do not infer that a
        # descendant without a local travel body has a supported binding.
        species["demo:inherited"] = {"class": "demo/Child", "ancestors": ["demo/Finch"]}
        hashes["class", "demo/Child.class"] = "d" * 64

        def analyze(extra=()):
            return port_motion.analyze(rows, IndexedReleaseHashes(hashes | dict(extra)), species)

        def select(report, kinds, *, custom=False):
            policy = {"controllers": {owners[kind][1]: controllers[owners[kind][1]] for kind in kinds},
                      "species": {kind: dict(bind=owners[kind][0], sha256="a" * 64,
                                            rust="crate::demo::swim") if custom else owners[kind][0]
                                  for kind in kinds}}
            return port_motion.select(report, policy)

        def entry(path, kind="class"):
            return ((kind, path), "c" * 64)

        baseline = analyze()
        self.assertEqual(baseline["candidates"], {kind: owner for kind, (owner, _) in owners.items()})
        self.assertNotIn("demo:inherited", baseline["species"])
        for kind, record in baseline["species"].items():
            self.assertEqual(record["travel"]["drag"], [0.9, 0.9, 0.9])
            self.assertEqual(record["control"]["speed"], 1.25)

        normal = {custom: select(baseline, owners, custom=custom) for custom in (False, True)}
        rust = {custom: port_motion.module(chosen) for custom, chosen in normal.items()}
        self.assertIn(b"speed: 1.25, yaw: 12.0", rust[False])
        self.assertIn(b"travel: crate::demo::swim", rust[True])

        for path, kind in (
            ("META-INF/versions/21/demo/Unrelated.class", "class"),
            ("META-INF/versions/21/demo/Finch$Nested.class", "class"),
            ("META-INF/versions/21x/demo/Finch.class", "class"),
            ("META-INF/versions/21/demo/Fins.class.bak", "class"),
            ("META-INF/versions/21/demo/Fins.class", "other"),
        ):
            with self.subTest(path=path, kind=kind):
                report = analyze([entry(path, kind)])
                self.assertEqual(report, baseline)
                for custom in (False, True):
                    self.assertEqual(port_motion.module(select(report, owners, custom=custom)), rust[custom])

        for blocked in (["demo/Finch"], ["demo/Fins"], ["demo/Finch", "demo/Fins"]):
            for version in ("9", "21", "01", "0"):
                with self.subTest(blocked=blocked, version=version):
                    report = analyze([entry(f"META-INF/versions/{version}/{owner}.class") for owner in blocked])
                    changed = report["species"]["demo:finch"]
                    self.assertEqual(changed["versioned_shadows"], sorted(blocked))
                    self.assertEqual({k: v for k, v in changed.items() if k != "versioned_shadows"},
                                     baseline["species"]["demo:finch"])
                    self.assertEqual(report["species"]["demo:other"], baseline["species"]["demo:other"])
                    self.assertEqual(report["candidates"], {"demo:other": "demo/Other"})
                    for custom in (False, True):
                        with self.assertRaisesRegex(ValueError, "demo:finch: review versioned travel/controller"):
                            select(report, owners, custom=custom)
                        chosen = select(report, ["demo:other"], custom=custom)
                        self.assertEqual(chosen, {"demo:other": normal[custom]["demo:other"]})
                        self.assertEqual(port_motion.module(chosen),
                                         port_motion.module({"demo:other": normal[custom]["demo:other"]}))


class MotionTest(JavaFixture):
    def jar(self, name, **changes):
        self.compile_fixture({**SOURCES, **{"demo/" + cls: code for cls, code in changes.items()}})
        path = self.root / (name + ".jar")
        with zipfile.ZipFile(path, "w") as archive:
            for file in (self.root / "demo").glob("*.class"):
                archive.write(file, "demo/" + file.name)
        return str(path)

    def test_control_binding_and_unchanged_caller_with_changed_helper(self):
        jar = self.jar("first")
        changed = self.jar("changed", Fins=SOURCES["demo/Fins"].replace("yaw) {}", "yaw) { speed++; }"))
        first, second = port_goals.batch([dict(jar=jar), dict(jar=changed, against=jar)],
                                         with_sounds=True)["releases"]
        kind = "demo:songbird"
        row = first["motion"]["species"][kind]
        self.assertEqual(row["travel"]["drag"], [0.875] * 3)
        self.assertEqual(row["travel"]["sink"], -0.02)
        self.assertEqual(second["motion"]["species"][kind]["sha256"], row["sha256"])
        self.assertEqual(second["motion"]["changed"], ["demo:rare", kind])
        rules = {"controllers": {"demo/Fins": {"sha256": row["control"]["sha256"], "default_yaw": 3}},
                 "species": {kind: "demo/Finch"}}
        with self.assertRaisesRegex(ValueError, "review aquatic controller"):
            port_motion.select(second["motion"], rules)
        port = self.root / "demo"
        (port / "Cargo.toml").write_text('[package]\nname = "demo"\n')
        policy = port / "motion-rules.json"
        policy.write_text(json.dumps(rules))
        with redirect_stdout(io.StringIO()):
            self.assertEqual(port_native.main([jar, "--motion", str(policy), "--port", str(port), "--write"]), 0)
        rust = (port / "src/release_motion.rs").read_text()
        self.assertIn('speed: 1.25, yaw: 12.0, travel: |_, mob, input|', rust)
        self.assertIn('swim(mob, input, false, false, [0.875, 0.875, 0.875], -0.02)', rust)
        first.update(port=str(port))
        generated, = port_plan.generated(first, first)
        self.assertEqual(generated["status"], "matches")

        selection = port_checks.generated([dict(port=str(port), jar=jar)], ["demo:song*"], [], "motion")
        check, = selection["cases"]
        self.assertEqual(check["swimming"][kind]["egg"], "demo:bird_egg")
        raw = port_motion_checks.scenario("demo", check["swimming"]).decode()
        self.assertIn("minecraft:movement_speed base set 0", raw)
        self.assertIn(r"following entity data: 0\.421875d$", raw)
        self.assertNotIn("minecraft:lava", raw)
        chosen = port_motion.select(first["motion"], rules)
        eggless = dict(first, entities={"eggs": {}})
        direct = port_motion_checks.load(port, eggless, chosen)
        script = port_motion_checks.scenario("demo", direct)
        self.assertIn(b"cmd summon demo:songbird ", script)
        self.assertNotIn(b"dispenser", script)
        ambiguous = dict(first, entities={"eggs": {k: {"entity": kind} for k in ("demo:a", "demo:b")}})
        self.assertEqual(port_motion_checks.load(port, ambiguous, chosen), {})
        (port / "motion-checks.json").write_text(json.dumps({kind: {"after_y": 0.8, "sha256": "0"*64}}))
        with self.assertRaisesRegex(ValueError, "additional vertical drag"):
            port_motion_checks.load(port, first, port_motion.select(first["motion"], rules))

    def test_changed_control_flow_and_replacement_are_refused(self):
        source = SOURCES["demo/Release"]
        jar = self.jar("guarded", Release=source.replace("getTarget() == null", "getTarget() != null")
                       .replace("public void travel", "void reset() { moveControl = null; } public void travel"))
        entry, = port_goals.batch([dict(jar=jar)], with_sounds=True)["releases"]
        row = entry["motion"]["species"]["demo:songbird"]
        self.assertIn("branch", row["travel_review"])
        self.assertIn("replaced", row["control_review"])
        self.assertEqual(entry["motion"]["candidates"], {})

    def test_reviewed_travel_keeps_checked_steering_and_explicit_water_expectations(self):
        source = SOURCES["demo/Release"].replace("getTarget() == null", "getTarget() != null")
        jar = self.jar("guarded", Release=source)
        changed = self.jar("edited", Release=source.replace("0.875", "0.75"))
        replaced = self.jar("reset", Release=source.replace(
            "public void travel", "void reset() { moveControl = null; } public void travel"))
        first, second, reset = port_goals.batch([dict(jar=p) for p in (jar, changed, replaced)],
                                                 with_sounds=True)["releases"]
        kind = "demo:songbird"
        row = first["motion"]["species"][kind]
        rules = {"controllers": {"demo/Fins": {"sha256": row["control"]["sha256"], "default_yaw": 3}},
                 "species": {kind: "demo/Finch"}}
        with self.assertRaisesRegex(ValueError, "branch"):
            port_motion.select(first["motion"], rules)
        spec = rules["species"][kind] = dict(bind="demo/Finch", sha256=row["sha256"], rust="crate::bird::swim")
        chosen = port_motion.select(first["motion"], rules)
        self.assertIn(b"speed: 1.25, yaw: 12.0, travel: crate::bird::swim", port_motion.module(chosen))
        self.assertEqual(port_motion_checks.load(self.root, first, chosen), {})
        checks = self.root / "motion-checks.json"
        checks.write_text(json.dumps({kind: dict(sha256=row["sha256"], drag=0.875, sink=0)}))
        case = port_motion_checks.load(self.root, first, chosen)[kind]
        self.assertEqual((case["egg"], case["drag"], case["sink"]), ("demo:bird_egg", 0.875, 0))
        with self.assertRaisesRegex(ValueError, "review changed"):
            port_motion.select(second["motion"], rules)
        spec["sha256"] = reset["motion"]["species"][kind]["sha256"]
        with self.assertRaisesRegex(ValueError, "replaced"):
            port_motion.select(reset["motion"], rules)
        spec["rust"] = "crate::bird::swim()"
        with self.assertRaisesRegex(ValueError, "invalid custom travel"):
            port_motion.select(first["motion"], rules)
