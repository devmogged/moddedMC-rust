import tempfile
import tomllib
import unittest
from pathlib import Path

import port_mob_cooldowns as checks


ROOT = Path(__file__).resolve().parents[1]
PROFILE = ROOT / "tests/fixtures/saints-dragons-feeding.toml"


class CooldownTests(unittest.TestCase):
    def setUp(self):
        self.spec = tomllib.loads(PROFILE.read_text(encoding="utf-8"))

    def test_consumed_slot_and_total_are_checked_twice_without_a_refill(self):
        script = checks.render(self.spec).decode()
        before, after = script.split("bot quit\nstop\nstart\n")
        self.assertIn("cmd save-all flush", before)
        self.assertNotIn("start-crash", script)
        self.assertNotIn("item replace", after)
        self.assertNotIn("cmd summon", after)
        for index, row in enumerate(self.spec["case"]):
            slot = checks.slot_for(index, row)
            item = row["input"]
            self.assertIn(f"Found 3 matching item && clear tester {item} 0", before)
            self.assertIn(f'Slot:{slot}b,id:"{item}",count:3', before)
            if slot >= 0:
                self.assertIn(f"bot hotbar {slot}", after)
                self.assertEqual(script.count(f"{{SelectedItemSlot:{slot}}}"), 2)
            else:
                self.assertIn("bot use-entity ravager 1025.5 100 1025.5 off", after)
                self.assertNotIn("hotbar -106", script)
            guard = f'await 15 {row["refusal"]}'
            self.assertEqual(after.count(guard), 1)
            for phase in after.split(guard):
                self.assertIn(f"Found 2 matching item && clear tester {item} 0", phase)
                self.assertIn(f'Slot:{slot}b,id:"{item}",count:2', phase)

    def test_last_blocked_tick_and_first_open_tick_are_distinct(self):
        script = checks.render(self.spec).decode()
        self.assertIn("remaining:20000", script)
        self.assertIn('data."saintsdragons:growth".stunted', script)
        sections = script.split("cmd tick sprint ")[1:]
        tick, observed = 0, {}
        for section in sections:
            tick += int(section.split("t\n", 1)[0])
            observed[tick] = section
        self.assertEqual(set(observed), {22, 23, 39, 40, 43, 44})
        for slot, row in enumerate(self.spec["case"]):
            for count in (1, 0):
                self.assertIn(checks.read(f"@e[tag=care_{slot},limit=1]", row["counter"],
                                          "remaining", count), observed[row["ticks"] - count])

    def test_single_unrelated_actor_has_no_inferred_seed_or_species_defaults(self):
        self.spec.update(name="care", mod="example", carrier="minecraft:cat",
                         tame="example:badge", ack="Trusted", case=[
                             dict(kind="example:helper", counter="example:rest", ticks=11,
                                  state="example:trust", field="value", before=1, after=2,
                                  input="example:token", refusal="Still resting")])
        text = checks.render(self.spec).decode()
        self.assertIn('data."example:rest".remaining', text)
        self.assertIn("bot use-entity cat", text)
        self.assertNotIn("saintsdragons", text)
        self.assertNotIn("remaining:20000", text)

    def test_rejects_ambiguous_or_unbounded_cases(self):
        first, second = self.spec["case"][:2]
        for change in ({"kind": second["kind"]}, {"input": second["input"]},
                       {"input": self.spec["tame"]}, {"counter": first["state"]},
                       {"hand": "left"}, {"hand": "off"}, {"ticks": True}, {"ticks": 1}, {"ticks": 201},
                       {"after": first["before"]}, {"before": False}, {"extra": None},
                       {"seed": {"field": first["field"], "value": 1}},
                       {"seed": {"field": "remaining", "value": True}}):
            with self.subTest(change), self.assertRaises(ValueError):
                checks.render(dict(self.spec, case=[dict(first, **change), second]))
        for cases in ([], [first] * 4):
            with self.assertRaises(ValueError):
                checks.render(dict(self.spec, case=cases))

    def test_rejects_freeform_commands_and_predicates(self):
        for key, value in (("name", "../escape"), ("mod", "m\nstop"), ("ack", "a.*"),
                           ("carrier", "other:cat"), ("tame", "minecraft:air")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                checks.render(dict(self.spec, **{key: value}))
        row = self.spec["case"][0]
        for key in ("input", "kind", "counter", "state", "field", "refusal"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                checks.render(dict(self.spec, case=[dict(row, **{key: "x\ncmd kill @e"})]))

    def test_check_mode_and_edited_output_guard(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / (self.spec["name"] + ".txt")
            self.assertEqual(checks.generate(PROFILE, root, False), [path.name])
            self.assertFalse(path.exists())
            self.assertEqual(checks.generate(PROFILE, root, True), [path.name])
            path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))
            self.assertEqual(checks.generate(PROFILE, root, False), [])
            path.write_bytes(path.read_bytes() + b"# manual\n")
            with self.assertRaisesRegex(ValueError, "manual or edited"):
                checks.generate(PROFILE, root, True)
            self.assertTrue(path.read_bytes().endswith(b"# manual\n"))


if __name__ == "__main__":
    unittest.main()
