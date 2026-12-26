"""One changing-in-place binder and one empty/filled bucket shape."""

import tempfile
import tomllib
import unittest
from pathlib import Path

import port_mob_containers as containers

TESTS = Path(__file__).resolve().parents[1] / "tests"
BINDER = TESTS / "fixtures/saints-dragons-binder-journal.toml"


def binder():
    return tomllib.loads(BINDER.read_text(encoding="utf-8"))


class MobContainersTest(unittest.TestCase):
    def test_opt_in_creative_release_matches_checked_in_journal(self):
        fixture = TESTS / "fixtures/saints-dragons-binder-creative-journal.toml"
        self.assertEqual(containers.generate(fixture, TESTS / "scenarios", False), [])
        scenario = containers.render({**binder(), "creative_single_use": True}).decode()
        self.assertIn("execute if entity @a[name=tester,gamemode=creative]", scenario)
        self.assertEqual(scenario.count("start-crash host_before_transfer_commit"), 1)
        self.assertEqual(scenario.count("recover-crash host_before_transfer_retirement"), 2)
        with self.assertRaises(ValueError):
            containers.render({**binder(), "creative_single_use": "yes"})

    def test_air_release_is_explicit_and_reuses_same_recovery_checks(self):
        fixture = TESTS / "fixtures/saints-dragons-binder-creative-air-journal.toml"
        self.assertEqual(containers.generate(fixture, TESTS / "scenarios", False), [])
        row = tomllib.loads(fixture.read_text(encoding="utf-8"))
        body = containers.render(row).decode()
        self.assertEqual(body.count("bot use-item off"), 4)
        self.assertEqual(body.count("bot fly on"), 4)
        self.assertEqual(body.count("cmd tp tester 1027.5 204 1026.5 0 0"), 4)
        self.assertEqual(body.count("execute positioned 1027.5 204 1026.5 if entity"), 4)
        self.assertEqual(body.count("if block 1027 204 1031 minecraft:air"), 3)
        self.assertIn("if block 1027 204 1031 minecraft:stone", body)
        self.assertIn(r"Could\ not\ release\ Ember\ here", body)
        retained = 'if data entity @e[tag=binder_recovery,limit=1] data."saintsdragons:binder_air_release"'
        consumed = 'unless data entity @e[tag=binder_recovery,limit=1] data."saintsdragons:binder_air_release"'
        self.assertEqual(body.count(retained), 3)
        self.assertEqual(body.count("following entity data: 1b$ && data get entity @e[tag=binder_recovery,limit=1] NoAI"), 3)
        self.assertEqual(body.count(consumed), 2)
        resume = "cmd data merge entity @e[tag=binder_recovery,limit=1] {NoAI:0b}"
        self.assertEqual(body.count(resume), 1)
        self.assertLess(body.rindex(retained), body.index(resume))
        self.assertLess(body.index(resume), body.index(consumed))
        self.assertIn("unless data entity @e[tag=binder_recovery,limit=1] NoAI", body)
        self.assertIn("await 10 Modified entity data of Ember", body)
        self.assertNotIn("bot use 1027 199 1027 up off", body)
        self.assertIn("CindervaneData.UUID", body)
        self.assertIn('execute if entity @a[name=tester,gamemode=creative]', body)
        self.assertEqual(body.count("recover-crash host_before_transfer_retirement"), 2)
        with self.assertRaises(ValueError):
            containers.render(binder() | {"air_release": True})
        with self.assertRaises(ValueError):
            containers.render(row | {"air_release": "yes"})
        for change in ({"air_obstruction_ack": ".*"}, {"air_recovery_key": 'qa:bad"key'}, {"air_release": False}):
            with self.subTest(change), self.assertRaises(ValueError):
                containers.render(row | change)

    def test_older_host_control_refuses_creative_but_releases_same_pet_in_survival(self):
        fixture = TESTS / "fixtures/saints-dragons-binder-older-host.toml"
        self.assertEqual(containers.generate(fixture, TESTS / "scenarios", False), [])
        row = tomllib.loads(fixture.read_text(encoding="utf-8"))
        body = containers.render(row).decode()
        self.assertNotIn("start-crash", body)
        self.assertEqual(body.count("bot use 1027 199 1027 up off"), 2)
        self.assertIn("newer\\ host", body)
        self.assertIn('execute if entity @a[name=tester,gamemode=survival]', body)
        self.assertIn("CindervaneData.UUID", body)
        with self.assertRaises(ValueError):
            containers.render(row | {"older_host_ack": ".*"})
        with self.assertRaises(ValueError):
            containers.render(binder() | {"older_host_ack": "Unsupported"})

    def test_binder_matches_the_checked_in_scenario(self):
        self.assertEqual(containers.generate(BINDER, TESTS / "scenarios", False), [])
        body = containers.render(binder()).decode()
        self.assertEqual(body.count("start-crash host_before_transfer_commit\n"), 2)
        self.assertEqual(body.count("start-crash host_after_transfer_commit\n"), 2)
        self.assertEqual(body.count("recover-crash host_before_transfer_retirement\n"), 4)
        self.assertEqual(body.count("expect injected process termination at "), 8)
        # Before every action and after both recoveries: same UUID and
        # independent control stacks, even when the item id never changes.
        for label, action, location in (("Capture", "bot use-entity ravager", "@e[tag=binder_recovery,limit=1] UUID"),
                                        ("Release", "bot use 1027 199 1027 up off", "CindervaneData.UUID")):
            section = body.split(f"# {label}:", 1)[1].split("\n# ", 1)[0]
            self.assertEqual(section.count(action), 2)
            for crash in section.split("start-crash ")[1:]:
                prior = crash.split(action)[0]
                self.assertIn(location, prior)
                self.assertIn('Slot:0b,id:"minecraft:diamond",count:5', prior)
                self.assertIn('Slot:-106b,id:"saintsdragons:cindervane_binder",count:1', prior)
                self.assertIn('."minecraft:custom_data".Marker', prior)
                self.assertIn(r"\[I; 114, 225, 336, 447\]", prior)
            self.assertEqual(section.count("recover-crash "), 2)
        normal = body.split("# A normal round trip", 1)[1]
        self.assertIn('."minecraft:custom_data".IsBound', normal)
        self.assertIn("CindervaneData.Health", normal)
        self.assertEqual(normal.count("if entity @e[tag=binder_recovery]"), 2)
        self.assertIn("unless entity @e[tag=binder_recovery]", normal)

    def test_bucket_shape_changes_id_and_carries_the_mob_in_a_dedicated_component(self):
        # Shape only: based on quark-slime-bucket.txt, not a Quark runtime claim.
        row = dict(name="tiny-slime", mod="quark", hand="main", empty="minecraft:bucket",
                   full="quark:slime_in_a_bucket", carrier="minecraft:slime", tag="sprout",
                   component="minecraft:bucket_entity_data", identity="Sprout", size=0,
                   uuid=[24, 81, 8, 22], health=1)
        text = containers.render(row).decode()
        self.assertIn("Size:0", text)
        self.assertNotIn("minecraft:custom_data", text)
        self.assertIn("bot use-entity slime 1027.5 200 1027.5 main", text)
        self.assertIn("bot use 1027 199 1027 up main", text)
        released, captured = text.split("# Release:", 1)
        self.assertIn("No items were found on player tester && clear tester quark:slime_in_a_bucket 0", released)
        self.assertIn('Slot:-106b,id:"minecraft:diamond",count:5', captured)
        self.assertIn('Slot:0b,id:"quark:slime_in_a_bucket",count:1', captured)
        self.assertIn('Inventory[{Slot:0b}].components."minecraft:bucket_entity_data".UUID', captured)
        self.assertIn("No items were found on player tester && clear tester minecraft:bucket 0", captured)

    def test_rejects_ambiguous_controls_and_executable_fields(self):
        for change in (dict(prepare="stop"), dict(mod="../native"), dict(hand="both"),
                       dict(uuid=[1, 2, True, 4]), dict(uuid=[0]*4), dict(uuid=[1, 2, 3, 2**31]),
                       dict(identity="Ember\nstop"), dict(payload='a"."b'), dict(payload="Marker"),
                       dict(marker=True), dict(tag="n,limit=1"), dict(carrier="test:custom"),
                       dict(health=0), dict(full="minecraft:diamond"), dict(empty="minecraft:air"),
                       dict(bound="CindervaneData"), dict(tame_ack=".*")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                containers.render(binder() | change)
        row = binder()
        del row["tame_item"]
        with self.assertRaises(ValueError):
            containers.render(row)

    def test_read_only_check_and_manual_edit_protection(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory).resolve()
            path = out / (binder()["name"] + ".txt")
            self.assertEqual(containers.generate(BINDER, out, False), [path.name])
            self.assertFalse(path.exists())
            self.assertEqual(containers.generate(BINDER, out, True), [path.name])
            raw = path.read_bytes()
            path.write_bytes(raw.replace(b"\n", b"\r\n"))
            self.assertEqual(containers.generate(BINDER, out, False), [])
            for edit in (raw + b"# edited\n", b"manual scenario\n"):
                path.write_bytes(edit)
                with self.assertRaisesRegex(ValueError, "manual or edited"):
                    containers.generate(BINDER, out, True)
                self.assertEqual(path.read_bytes(), edit)


if __name__ == "__main__":
    unittest.main()
