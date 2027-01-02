import hashlib
import re
import tempfile
import tomllib
import unittest
from pathlib import Path

import port_mob_cooldowns as checks


ROOT = Path(__file__).resolve().parents[1]
PROFILE = ROOT / "tests/fixtures/saints-dragons-feeding.toml"
WITNESS_PROFILE = ROOT / "tests/fixtures/saints-dragons-feeding-tick-observations.toml"


class CooldownTests(unittest.TestCase):
    def setUp(self):
        self.spec = tomllib.loads(PROFILE.read_text(encoding="utf-8"))
        self.reviewed_spec = tomllib.loads(WITNESS_PROFILE.read_text(encoding="utf-8"))
        self.reviewed_witness = self.reviewed_spec["witness"]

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
                self.assertIn("bot use-entity ravager 1031.5 100 1025.5 off", after)
                self.assertNotIn("hotbar -106", script)
            guard = f'await 15 {row["refusal"]}'
            self.assertEqual(after.count(guard), 1)
            for phase in after.split(guard):
                self.assertIn(f"Found 2 matching item && clear tester {item} 0", phase)
                self.assertIn(f'Slot:{slot}b,id:"{item}",count:2', phase)

    def test_same_chunk_tracking_and_teleport_witnesses_precede_paid_checks(self):
        script = checks.render(self.spec).decode()
        before, after = script.split("bot quit\nstop\nstart\n")
        self.assertEqual({checks.arena_x(i) // 16 for i in range(3)}, {64})
        self.assertIn("cmd tp tester 1031.5 100 1028.5\n" +
                      checks.teleport_ack(1031) + "\ncmd save-all flush", before)
        for slot in range(3):
            x = checks.arena_x(slot)
            for phase in (before, after):
                witness = checks.teleport_ack(x)
                visibility = f"bot expect entity-within 20 minecraft:ravager near {x}.5 100 1025.5 within 1 count 1"
                self.assertIn(witness + "\n" + visibility, phase)
        self.assertNotIn("cmd summon", after)

    def test_last_blocked_tick_and_first_open_tick_are_distinct(self):
        script = checks.render(self.spec).decode()
        self.assertIn("remaining:20000", script)
        self.assertIn('data."saintsdragons:growth".stunted', script)
        sections = script.split("cmd tick step ")[1:]
        tick, observed = 0, {}
        for section in sections:
            tick += int(section.split("t\n", 1)[0])
            observed[tick] = section
        self.assertEqual(set(observed), {1, 22, 23, 24, 39, 40, 41, 43, 44, 45})
        self.assertEqual(script.count("add care_warmup"), 3)
        for slot, row in enumerate(self.spec["case"]):
            tag = f"tag=care_{slot}"
            self.assertIn(f"if entity @e[{tag},nbt={checks.remaining(row, row['ticks'])}] "
                          f"run tag @e[{tag}] add care_warmup", observed[1])
            for tick, section in observed.items():
                if tick <= row["ticks"]:
                    self.assertIn(f"if entity @e[{tag}] unless entity ", section)
                    for offset, prefix in ((0, "!"), (1, "")):
                        expected = row["ticks"] - tick + offset
                        nbt = '{data:{"' + row["counter"] + '":{remaining:' + str(expected) + '}}}'
                        self.assertIn(f"unless entity @e[{tag},tag={prefix}care_warmup,nbt=!{nbt}]", section)
            self.assertIn(checks.read(f"@e[{tag},limit=1]", row["counter"], "remaining", 0),
                          observed[row["ticks"] + 1])

    def test_shortest_clock_can_stop_at_one_without_zero_sprint_or_reseeding(self):
        self.spec["case"] = self.spec["case"][:1]
        self.spec["case"][0]["ticks"] = 2
        script = checks.render(self.spec).decode().split("cmd tick freeze", 1)[1]
        self.assertNotIn("step 0t", script)
        self.assertEqual(script.count("step 1t"), 3)
        self.assertNotIn("data merge", script.split("cmd tick step", 1)[1])
        self.assertNotIn("data modify", script)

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

    def sprint_baseline(self):
        # Remove only the exact timing changes to compare the original sprint
        # diagnostics with the same paid actions and per-actor assertions.
        script = checks.render(self.spec).decode()
        self.assertNotIn("cmd tick sprint", script)
        previous = 0
        for tick in (0, 1, 22, 23, 24, 39, 40, 41, 43, 44, 45):
            receipt = 71000 + tick
            fence = (rf"await-cmd 30 ^Completed overworld game time {receipt}: [0-9]+ tick\(s\)$"
                     f" && tick query completed {receipt}\n")
            day = rf"await-cmd 15 ^Timeline minecraft:day is at {6000 + tick} tick\(s\)$ && time query daytime"
            if tick == 0:
                block = fence + "cmd gamerule minecraft:advance_time true\ncmd time set noon\n" + day + "\n"
                original = ""
            else:
                block = f"cmd tick step {tick - previous}t\n" + fence + day + "\n"
                original = f"cmd tick sprint {tick - previous}t\n" + r"await 90 commands\.tick\.sprint\.report" + "\n"
            self.assertEqual(script.count(block), 1)
            script = script.replace(block, original)
            previous = tick
        return script

    def test_frozen_steps_fence_exact_elapsed_ticks_and_preserve_reviewed_checks(self):
        generated = checks.render(self.spec)
        scenario = ROOT / "tests/scenarios/saints-dragons-feeding-restart.txt"
        self.assertEqual(scenario.read_bytes().replace(b"\r\n", b"\n"), checks.header(generated) + b"\n" + generated)
        self.assertEqual(hashlib.sha256(self.sprint_baseline().encode()).hexdigest(),
                         "de0727d803d7f73fbab1783808678d3497a1ebbcbe1dde440d2822acd87acc4e")

    def test_checked_in_witness_adds_readonly_observations_without_weakening_guards(self):
        plain = self.sprint_baseline()
        spec = self.reviewed_spec
        self.assertEqual({key: value for key, value in spec.items() if key not in ("name", "witness")},
                         {key: value for key, value in self.spec.items() if key != "name"})
        generated = checks.render(spec)
        expected = checks.header(generated) + b"\n" + generated
        scenario = ROOT / "tests/scenarios/saints-dragons-feeding-tick-observations.txt"
        self.assertEqual(scenario.read_bytes().replace(b"\r\n", b"\n"), expected)
        active = generated.decode()
        restore = [checks.restore_actor(spec["carrier"], i, row, checks.arena_x(i))
                   for i, row in enumerate(spec["case"])]
        both = [line for side in ("before", "after")
                for line in checks.clock_witness(side, spec["case"], [1])]
        self.assertEqual(len(both), 12)
        self.assertEqual(active.count("time query gametime"), 2)
        self.assertEqual(active.count("limit=1] Tags"), 2)
        for row in spec["case"]:
            self.assertEqual(active.count(f'data."{row["counter"]}".remaining'),
                             plain.count(f'data."{row["counter"]}".remaining') + 2)
        self.assertTrue(all(active.count(line) == 1 for line in restore))
        self.assertTrue(all(line.startswith("# ") or " && data get " in line
                            or " && time query " in line for line in both))
        for line in restore + both:
            active = active.replace(line + "\n", "", 1)
        self.assertEqual(active, plain)
        self.assertLess(generated.find(b"Observation-only before"),
                        generated.find(b"Observation-only after"))

    def test_unrelated_carrier_can_opt_in_without_saints_defaults(self):
        row = dict(kind="example:helper", counter="example:rest", ticks=2,
                   state="example:trust", field="value", before=1, after=2,
                   input="example:token", refusal="Still resting")
        spec = dict(self.spec, name="care", mod="example", carrier="minecraft:cat",
                    tame="example:badge", ack="Trusted", case=[row],
                    witness=dict(restore_actors=True, sprint_end=[2], tag_cases=[0]))
        text = checks.render(spec).decode()
        self.assertIn('type=minecraft:cat,tag=care_0,distance=..1', text)
        self.assertIn('mob:"example:helper"', text)
        self.assertIn('data."example:rest".remaining', text)
        self.assertNotIn("saintsdragons", text)

    def test_witness_policy_rejects_unreachable_duplicate_or_untrusted_inputs(self):
        for change in ({"sprint_end": [1]}, {"sprint_end": [25]}, {"sprint_end": [24, 24]},
                       {"sprint_end": [40, 24]}, {"sprint_end": [True]}, {"sprint_end": "24"},
                       {"tag_cases": [True]}, {"tag_cases": [3]}, {"tag_cases": [1, 1]},
                       {"sprint_end": [], "tag_cases": [1]}, {"restore_actors": "on"},
                       {"restore_actors": False, "sprint_end": [], "tag_cases": []},
                       {"command": "stop"}):
            with self.subTest(change), self.assertRaises(ValueError):
                checks.render(dict(self.spec, witness=dict(self.reviewed_witness, **change)))
        with self.assertRaises(ValueError):
            checks.render(dict(self.spec, witness=None))


    def test_correlated_receipts_preserve_exact_guards_and_tick_schedule(self):
        profile = ROOT / "tests/fixtures/saints-dragons-feeding-correlated-ack.toml"
        spec = tomllib.loads(profile.read_text(encoding="utf-8"))
        generated = checks.render(spec)
        path = ROOT / "tests/scenarios/saints-dragons-feeding-correlated-ack.txt"
        self.assertEqual(path.read_bytes().replace(b"\r\n", b"\n"),
                         checks.header(generated) + b"\n" + generated)
        plain = self.sprint_baseline()
        lines = generated.decode().splitlines()
        sent = {}
        for row in spec["receipt"]:
            holder, score = row["holder"], row["score"]
            matching = [idx for idx, line in enumerate(lines)
                        if line.endswith(f" run scoreboard players get {holder} sd_timer")]
            self.assertEqual(len(matching), 1)
            idx = matching[0]
            marker, query = lines[idx].removeprefix("await-cmd 15 ").split(" && ", 1)
            sent[holder] = (re.compile(marker), score)
            original = query.removesuffix(f" run scoreboard players get {holder} sd_timer")
            lines[idx] = f"await-cmd 15 ^Test passed$ && {original}"
        for holder, (regex, score) in sent.items():
            self.assertRegex(f"{holder} has {score} [sd_timer]", regex)
            self.assertRegex(f"{holder} has {score} sd_timer", regex)
            self.assertNotRegex(f"{holder}x has {score} [sd_timer]", regex)
            self.assertNotRegex(f"x{holder} has {score} [sd_timer]", regex)
            self.assertNotRegex(f"{holder} has {score}0 [sd_timer]", regex)
            self.assertNotRegex(f"{holder} has 1{score} [sd_timer]", regex)
            self.assertNotRegex(f"{holder} has {score} [sd_timer_extra]", regex)
            self.assertNotRegex(f"unexpected {holder} has {score} [sd_timer]", regex)
            self.assertNotRegex("Test passed", regex)
            self.assertNotRegex(f"Set [sd_timer] for {holder} to {score}", regex)
            self.assertNotRegex("sd_receipt_control has 901 sd_timer", regex)
            for other, (_, other_score) in sent.items():
                if other != holder:
                    self.assertNotRegex(f"{other} has {other_score} sd_timer", regex)
        setup = list(checks.receipt_setup(
            {(row["tick"], row["case"]): (row["holder"], row["score"]) for row in spec["receipt"]}))
        restored = [checks.restore_actor(spec["carrier"], i, row, checks.arena_x(i))
                    for i, row in enumerate(spec["case"])]
        for line in setup + restored:
            lines.remove(line)
        self.assertEqual("\n".join(lines) + "\n", plain)

    def test_correlated_receipt_accepts_unrelated_actor_with_bounded_checkpoints(self):
        row = dict(kind="example:helper", counter="example:rest", ticks=2,
                   state="example:trust", field="value", before=1, after=2,
                   input="example:token", refusal="Still resting")
        case = dict(tick=2, case=0, holder="sd_other", score=9)
        spec = dict(self.spec, name="care", mod="example", carrier="minecraft:cat",
                    tame="example:badge", ack="Trusted", case=[row], receipt=[case])
        text = checks.render(spec).decode()
        self.assertIn(r"^sd_other has 9 (?:\[sd_timer\]|sd_timer)$", text)
        self.assertIn('example:rest":{remaining:0}', text)
        self.assertNotIn("saintsdragons", text)
        for change in ({"tick": 1}, {"tick": 3}, {"tick": True}, {"case": 1}, {"case": False},
                       {"score": 0}, {"score": 901}, {"score": False},
                       {"holder": "sd_receipt_control"}, {"holder": "sd_x.*"},
                       {"holder": "sd_x\nstop"}, {"command": "stop"}):
            with self.subTest(change), self.assertRaises(ValueError):
                checks.render(dict(spec, receipt=[dict(case, **change)]))
        with self.assertRaises(ValueError):
            checks.render(dict(spec, receipt=[]))
        with self.assertRaises(ValueError):
            checks.render(dict(spec, receipt=[case, dict(case, holder="sd_two", score=10)]))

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
