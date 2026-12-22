import hashlib
from pathlib import Path
import tempfile
import unittest
import zipfile

import port_goals as goals
from port_test_fixture import JavaFixture
from test_port_entities import SOURCES as ENTITY_SOURCES
from test_port_goals import SOURCES as GOAL_SOURCES
from port_custom_target_review import load_policy, review_release, review_target_selectors

AI = "net/minecraft/world/entity/ai/goal/"
PKG = "com/github/alexthe666/alexsmobs/entity/"
CLASS = PKG + "ai/EntityAINearestTarget3D"
NEAREST = "target/NearestAttackableTargetGoal"
S, H = "alexsmobs:skelewag", "alexsmobs:hammerhead_shark"
reviewed = {S: (PKG+"EntitySkelewag", CLASS), H: (PKG+"EntityHammerheadShark", CLASS)}

def target(priority, constructor=CLASS):
    return dict(priority=priority, selector="targets", constructor=constructor,
                review="custom or unsupported goal")
def rows(s, h):
    return {"entities":{"supported":{k:{"class":v[0]} for k,v in reviewed.items()}},
            "classes":{reviewed[S][0]:s, reviewed[H][0]:h}}

class ExactSourceModel(unittest.TestCase):
    def test_binding_metadata_does_not_hide_a_custom_target_or_enable_a_plan(self):
        bound = target(4) | {
            "review": "needs custom Rust goal",
            "binding": {"controls": ["TARGET"], "sha256": "a" * 64},
        }
        report = rows([bound, bound | {"priority": 5, "sdk": {"stateful": "crate::Goal"}}], [])
        picked = review_target_selectors(report, reviewed)
        self.assertEqual(picked[S]["sites"], [{"constructor": CLASS, "priority": 4}])
        self.assertNotIn("binding", picked[S])
        self.assertNotIn("sdk", picked[S])

    def test_exact_alex_selector_priority_rows_as_review_only(self):
        report = rows([target(1, AI+"target/HurtByTargetGoal"),target(2),target(3)],
                      [target(1, AI+"target/HurtByTargetGoal"),target(2),target(2),target(2),target(3)])
        picked = review_target_selectors(report, reviewed)
        self.assertEqual([x["priority"] for x in picked[S]["sites"]],[2,3])
        self.assertEqual(picked[S]["tied_priorities"],[])
        self.assertEqual(picked[H]["tied_priorities"],[2])
        self.assertEqual(set(picked[S]),{"owner","sites","tied_priorities","unresolved_rows","evidence"})
        self.assertTrue(all(set(x)=={"constructor","priority"} for x in picked[H]["sites"]))

    def test_wrong_owner_name_selector_unsupported_shape_or_bool_do_not_bind(self):
        rs = rows([target(True), target(2, "demo/EntityAINearestTarget3D"),
                   target(2) | {"selector":"goals"}, target(2) | {"sdk":{}},
                   target(2) | {"review":"indirect goal or priority"}], [])
        self.assertEqual(review_target_selectors(rs, reviewed), {})
        rs["entities"]["supported"][S]["class"]="demo/EntitySkelewag"
        rs["classes"][reviewed[S][0]]=[target(2)]
        self.assertEqual(review_target_selectors(rs, reviewed), {})

    def test_old_native_player_then_dolphin_unchanged(self):
        def typed(priority, value):
            return dict(priority=priority, selector="targets", constructor=AI+NEAREST,
                        sdk=dict(nearest=value, check_interval=10, check_can_navigate=False))
        report = rows([typed(2,"minecraft:player"),typed(3,"minecraft:dolphin")],[])
        self.assertEqual(review_target_selectors(report, reviewed), {})

class PinnedPolicy(unittest.TestCase):
    def test_checked_in_policy_is_scoped_to_exact_release(self):
        root = Path(__file__).resolve().parent.parent
        digest, policy = load_policy(root / "tests/fixtures/port-import/alexs-mobs-custom-target-review.json")
        self.assertEqual(digest, "16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c")
        self.assertEqual(policy, reviewed)

    def test_release_digest_is_verified_before_scanner_and_on_normalized_receipt(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar = Path(tmp) / "synthetic.jar"
            jar.write_bytes(b"footprint")
            pin = hashlib.sha256(jar.read_bytes()).hexdigest()
            report = rows([target(2)], [])
            calls = []
            def scan(paths, *, with_sounds):
                self.assertEqual(paths, [{"jar": str(jar)}])
                self.assertTrue(with_sounds)
                calls.append(True)
                return {"releases": [report]}
            with self.assertRaisesRegex(ValueError, "release digest"):
                review_release(jar, ("0" * 64, reviewed), scan)
            self.assertFalse(calls)
            report["sha256"] = "0" * 64
            with self.assertRaisesRegex(ValueError, "scanner release digest"):
                review_release(jar, (pin, reviewed), scan)
            report["sha256"] = pin
            result = review_release(jar, (pin, reviewed), scan)
            self.assertTrue(result["review_only"])
            self.assertEqual(result["not_observed"], [H])


class RealCustomTargetScan(JavaFixture):
    def test_registered_owner_custom_tie_coexists_with_unchanged_vanilla(self):
        code = dict(ENTITY_SOURCES)
        ai = goals.AI
        entity = goals.ENTITY
        code[entity + "Mob"] = code[entity + "Mob"].replace("class Mob {", f"class Mob {{ public {ai.replace('/', '.')}GoalSelector targetSelector;")
        code[ai+"GoalSelector"] = GOAL_SOURCES[ai+"GoalSelector"]
        code[ai+"Goal"] = """public class Goal {
            public enum Flag { TARGET }
            public void setFlags(java.util.EnumSet<Flag> flags) {}
        }"""
        code[entity+"player/Player"] = GOAL_SOURCES[entity+"player/Player"]
        code[entity+"animal/Dolphin"] = "public class Dolphin {}"
        code[ai+goals.NEAREST] = """public class NearestAttackableTargetGoal extends net.minecraft.world.entity.ai.goal.Goal {
            public NearestAttackableTargetGoal(net.minecraft.world.entity.Mob m, Class<?> type, boolean see) {}
        }"""
        code["demo/CustomTarget"] = """public class CustomTarget extends net.minecraft.world.entity.ai.goal.Goal {
            public CustomTarget(Finch finch) { setFlags(java.util.EnumSet.of(Flag.TARGET)); }
            public CustomTarget(net.minecraft.world.entity.Mob m, Class<?> type, boolean see) {}
        }"""
        code["demo/Release"] = code["demo/Release"].replace(
            "Finch(EntityType type, Level level) {}",
            """Finch(EntityType type, Level level) {}
            protected void registerGoals() {
                targetSelector.addGoal(1, new CustomTarget(this, net.minecraft.world.entity.player.Player.class, true));
                targetSelector.addGoal(2, new CustomTarget(this));
                targetSelector.addGoal(3, new CustomTarget(this, net.minecraft.world.entity.animal.Dolphin.class, true));
                targetSelector.addGoal(3, new net.minecraft.world.entity.ai.goal.target.NearestAttackableTargetGoal(this,
                    net.minecraft.world.entity.player.Player.class, true));
            }""",
        )
        self.compile_fixture(code)
        jar = self.root / "custom-targets.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for f in sorted((self.root / "demo").glob("*.class")):
                archive.write(f, f"demo/{f.name}")
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        observed = []
        def scan(entries, *, with_sounds):
            actual = goals.batch(entries, with_sounds=with_sounds)
            observed.append(actual["releases"][0])
            return actual
        picked = review_release(jar, (digest, {
            "demo:songbird": ("demo/Finch", "demo/CustomTarget"),
            "demo:rare": ("demo/Finch", "demo/OtherCustomTarget"),
        }), scan)
        row, = observed
        self.assertEqual(row["entities"]["supported"]["demo:songbird"]["class"], "demo/Finch")
        self.assertEqual([g["priority"] for g in row["classes"]["demo/Finch"]], [1, 2, 3, 3])
        self.assertIn("binding", row["classes"]["demo/Finch"][1])
        self.assertEqual(row["classes"]["demo/Finch"][-1]["sdk"]["nearest"], "minecraft:player")
        info = picked["species"]["demo:songbird"]
        self.assertEqual([x["priority"] for x in info["sites"]], [1, 2, 3])
        self.assertEqual(info["tied_priorities"], [3])
        self.assertEqual(picked["not_observed"], ["demo:rare"])
        self.assertNotIn("draft", info)
        self.assertNotIn("sdk", info)

if __name__ == "__main__":
    unittest.main(verbosity=2)
