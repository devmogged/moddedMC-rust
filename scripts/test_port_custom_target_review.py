import hashlib
from pathlib import Path
import tempfile
import unittest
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
        digest, policy = load_policy(root / "mods/alexs-mobs/custom-target-review.json")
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


if __name__ == "__main__":
    unittest.main(verbosity=2)
