"""Hand-to-actor scenarios must distinguish exact outcomes on every recovery boot."""

import tempfile
import tomllib
import unittest
from pathlib import Path

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
FIXTURE = TESTS / "fixtures/quark-parrot-eggs.toml"


def sample():
    return dict(name="sample", mods=["demo"], actor=dict(
        projectile="demo:thrown", result="demo:hatch", field="Pattern", variants={"demo:blue": 7}))


class ActorChecks(unittest.TestCase):
    def test_five_variants_survival_creative_and_three_decision_boundaries(self):
        row = tomllib.loads(FIXTURE.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 5)
        self.assertEqual(port_recovery.generate(FIXTURE, TESTS / "scenarios", False), [])
        live = cases["quark-parrot-eggs.txt"].decode()
        for item, value in row["actor"]["variants"].items():
            self.assertIn(f"with {item}[", live)
            self.assertIn(f"nbt={{Variant:{value}}}", live)
        self.assertIn("bot use-item main", live)
        self.assertIn("bot use-item off", live)
        self.assertIn("cmd gamemode creative tester", live)
        self.assertIn("quark:content/throw_parrot_egg=true", live)
        for point in port_recovery.TRANSFER:
            suffix = point.removeprefix("host_").replace("_", "-")
            body = cases[f"quark-parrot-eggs-{suffix}.txt"].decode()
            self.assertIn(f"start-crash {point}", body)
            self.assertEqual(body.count("bot use-item off"), 1)
            before = point == "host_before_transfer_commit"
            for boot in body.rsplit("\nstart\n", 2)[1:]:
                self.assertIn(f'Slot:-106b,id:"quark:egg_parrot_gray",count:{2 if before else 1}', boot)
                self.assertIn('"minecraft:custom_data":{Marker:42}', boot)
                self.assertIn("Found 2304 matching item", boot)
                self.assertIn("unless entity @e[type=quark:parrot_egg]", boot)
                self.assertIn("unless entity @e[type=minecraft:parrot]" if before else "nbt={Variant:4}", boot)

    def test_other_mod_without_advancement_and_guarded_writes(self):
        cases = port_recovery.render(sample())
        live = cases["sample.txt"].decode()
        self.assertIn("nbt={Pattern:7}", live)
        self.assertNotIn("advancements=", live)
        self.assertNotIn("quark", live)
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp)
            self.assertEqual(len(port_recovery.generate(FIXTURE, output, True)), 5)
            edited = output / "quark-parrot-eggs.txt"
            edited.write_bytes(edited.read_bytes() + b"# keep this\n")
            with self.assertRaisesRegex(ValueError, "refusing to overwrite"):
                port_recovery.generate(FIXTURE, output, True)

    def test_rejects_commands_invalid_selectors_and_ambiguous_variants(self):
        for invalid in [dict(field="A:2}]\ncmd kill tester"), dict(projectile="demo:egg,tag=any"),
                        dict(result="demo:thrown"), dict(advancement="x:\nstart"), dict(variants={}),
                        dict(variants={"demo:item": True}), dict(variants={"demo:a": 3, "demo:b": 3}),
                        dict(variants={"minecraft:air": 2}), dict(variants={"demo:a": 2**31})]:
            row = sample()
            row["actor"].update(invalid)
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_recovery.render(row)
        with self.assertRaises(ValueError):
            port_recovery.render(dict(sample(), trigger="cmd kill tester"))


if __name__ == "__main__":
    unittest.main()
