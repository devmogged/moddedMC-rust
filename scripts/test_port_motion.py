"""Real javac fixtures for branch-sensitive motion matching and helper updates."""

import io
import json
import zipfile
from contextlib import redirect_stdout

import port_checks
import port_goals
import port_motion
import port_motion_checks
import port_native
import port_plan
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
