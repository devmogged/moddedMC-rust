"""Protect hand-edited scenarios and the transaction decision each boot must observe."""

import tempfile
import tomllib
import unittest
from pathlib import Path

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
GRID = TESTS / "fixtures/refinedstorage-grid-external.toml"


class RecoveryTest(unittest.TestCase):
    def test_grid_replays_exact_decision_twice(self):
        cases = port_recovery.render(tomllib.loads(GRID.read_text(encoding="utf-8")))
        self.assertEqual(len(cases), 4)
        for suffix, point in (("normal", None),
                              ("before-transfer-commit", "host_before_transfer_commit"),
                              ("after-transfer-commit", "host_after_transfer_commit"),
                              ("before-transfer-retirement", "host_before_transfer_retirement")):
            body = cases[f"refinedstorage-grid-external-{suffix}.txt"].decode()
            self.assertEqual(body.count("bot inventory-click"), 1)
            if point:
                self.assertIn(f"start-crash {point}\n", body)
                self.assertIn(f"await-crash\nexpect injected process termination at {point}\n", body)
            else:
                self.assertNotIn("start-crash", body)
            first, second = body.rsplit("\nstart\n", 2)[1:]
            for boot in (first, second):
                if suffix == "before-transfer-commit":
                    self.assertIn("if data block 3 150 3 Items", boot)
                    self.assertIn("No items were found on player tester", boot)
                    self.assertNotIn("Inventory[", boot)
                else:
                    self.assertIn("if data entity tester Inventory", boot)
                    self.assertIn("Marker:47", boot)
                    self.assertIn(r"block data: \[\]", boot)

    def test_two_party_handoff_observes_owner_and_ledger_on_both_boots(self):
        spec = TESTS / "fixtures/recruits-unit-handoff.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        for name, raw in cases.items():
            script = raw.decode()
            self.assertEqual(script.count("bot cmd recruits transfer @e[tag=charge,limit=1] bob"), 1)
            before = name.endswith("-before-transfer-commit.txt")
            for boot in script.rsplit("\nstart\n", 2)[1:]:
                for player, count in (("alice", int(before)), ("bob", int(not before))):
                    self.assertEqual(boot.count(f"botstart {player}\n"), 1)
                    session = boot.split(f"botselect {player}\n", 1)[1].split("\nbotselect ", 1)[0]
                    self.assertIn(f"bot cmd recruits status\nawait 15 Your {count} loaded recruits", session)
                    self.assertIn(f"getUnitsCount {player}\n", boot)
                    self.assertIn(rf"{player}\ has\ {count}\ recruits$", boot)
                self.assertEqual(boot.count("bot quit\n"), 2)

    def test_handoff_computes_nonempty_recipient_and_escapes_literal_reply(self):
        row = tomllib.loads((TESTS / "fixtures/recruits-unit-handoff.toml").read_text(encoding="utf-8"))
        handoff = row["handoff"] | {"totals": [9, 3], "amount": 4, "reply": "{player}: {count} unit(s)."}
        cases = port_recovery.render(row | {"handoff": handoff})
        script = cases["recruits-unit-handoff-normal.txt"].decode()
        self.assertIn(r"alice:\ 5\ unit\(s\)\.$", script)
        self.assertIn(r"bob:\ 7\ unit\(s\)\.$", script)

    def test_handoff_refuses_aliases_unobservable_balances_and_extra_triggers(self):
        row = tomllib.loads((TESTS / "fixtures/recruits-unit-handoff.toml").read_text(encoding="utf-8"))
        for invalid in ({"recipient": "ALICE"}, {"source": "alice\nstop"}, {"source": "a" * 17},
                        {"totals": [True, 0]}, {"totals": [1]}, {"totals": [1, -1]},
                        {"totals": [1, 2**31 - 1]}, {"amount": 0}, {"amount": False}, {"amount": 2},
                        {"reply": "{player} has units"}, {"reply": "{player} {count} {unknown}"},
                        {"reply": "{player} has {count}\tunits"}, {"query": "get\nstop"},
                        {"query": "get " + "a" * 125}, {"extra": 0}):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_recovery.render(row | {"handoff": row["handoff"] | invalid})
        for invalid in ({"trigger": "bot cmd transfer bob"}, {"trigger": row["trigger"] + "\nstop"},
                        {"before": "cmd say OK"}, {"after": "botstart bob\nawait 10 joined as bob"},
                        {"after": row["after"] + row["trigger"].replace("{recipient}", "bob")},
                        {"load": "start-crash host_before_transfer_commit"}, {"drop": False}):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_recovery.render(row | invalid)

    def test_manual_visit_checks_frozen_decision_then_live_retry_without_reissue(self):
        spec = TESTS / "fixtures/recruits-upkeep-split.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        for name, raw in cases.items():
            script = raw.decode()
            self.assertEqual(script.count("bot cmd recruits upkeep "), 1)
            self.assertEqual(script.count("cmd tick unfreeze"), 1)
            frozen, live = script.split("\nstart frozen\n")[1].split("cmd tick unfreeze\n")
            first = ("settled" if name.endswith("-normal.txt") else
                     "before" if name.endswith("-before-transfer-commit.txt") else "after")
            self.assertEqual(frozen.strip(), row[first].strip())
            self.assertEqual(live.count(row["settled"].strip()), 2)
            self.assertIn("\nstart\n" + row["settled"].strip() + "\nstop\n", live)

    def test_manual_retry_rejects_other_modes_and_uncontrolled_ticks(self):
        row = tomllib.loads((TESTS / "fixtures/recruits-upkeep-split.toml").read_text(encoding="utf-8"))
        for extra in ({"resume": True}, {"drop": True}, {"machine": {}}, {"handoff": {}},
                      {"before": "cmd tick unfreeze\nawait 15 OK"}, {"settled": []},
                      {"settled": "cmd say OK"}, {"settled": "start\nawait 10 OK"},
                      {"settled": "config-file a.json b.json\nawait 10 OK"}, {"mods": ["../bad"]}):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                port_recovery.render(row | extra)
        with self.assertRaises(ValueError):
            port_recovery.render(row, settled="await 15 ignored")
        with self.assertRaises(ValueError):
            port_recovery.render(row, automatic=True)

    def test_overflow_fixtures_match(self):
        spec = TESTS / "fixtures/storagenetwork-overflow.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])

    def test_inventory_break_recovers_every_marked_stack_and_no_duplicates(self):
        spec = TESTS / "fixtures/cmr-smithing-break.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 7)
        for path, raw in cases.items():
            action, *boots = raw.decode().rsplit("\nstart\n", 2)
            self.assertEqual(action.count("minecraft:air destroy"), 1)
            self.assertEqual(len(boots), 2)
            for boot in boots:
                self.assertNotIn("minecraft:air destroy", boot)
                if path.endswith("-before-transfer-commit.txt"):
                    self.assertIn("unless entity @e[type=minecraft:item", boot)
                    self.assertIn("Template.Items[", boot)
                    self.assertIn("Addition.Items[", boot)
                else:
                    self.assertIn("if block 132 150 132 minecraft:air", boot)
                    self.assertIn('Item:{id:"cmr:smithing_press",count:1}', boot)
                    self.assertEqual(boot.count("Count: 1$"), 3)
                    self.assertIn("Count: 3$", boot)
                for marker in (2688, 2689):
                    self.assertEqual(boot.count(f"Marker:{marker}"), 1)

    def test_inventory_break_rejects_overlapping_or_invalid_stacks(self):
        spec = TESTS / "fixtures/cmr-smithing-break.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cfg = row["break_inventory"]
        left, right = cfg["contents"]
        for change in (dict(path=left["path"]), dict(marker=left["marker"]), dict(count=True),
                       dict(path="A\nstop"), dict(item="minecraft:air"), dict(count=100),
                       dict(item=cfg["drop"], count=1)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(dict(row, break_inventory=dict(cfg, contents=[left, right | change])))
        for change in (dict(contents=[]), dict(pos=[0, 1]), dict(drop="x:bad\ncrash"), dict(block="air")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(dict(row, break_inventory=cfg | change))

    def test_result_recovery_accounts_for_grid_destination_and_world(self):
        spec = TESTS / "fixtures/sophisticated-storage-crafting-overflow.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 7)
        for path, body in cases.items():
            trigger, *boots = body.decode().rsplit("\nstart\n", 2)
            self.assertEqual(trigger.count("bot inventory-click 14 shift-left"), 1)
            for boot in boots:
                self.assertNotIn("bot inventory-click 14", boot)
                if path.endswith("-before-transfer-commit.txt"):
                    self.assertIn("slot 10 minecraft:honey_bottle 2", boot)
                    self.assertIn("unless entity @e[type=minecraft:item,", boot)
                    self.assertIn("unless data block 1025 100 1025 Items[0]", boot)
                else:
                    self.assertIn("slot 10 minecraft:glass_bottle 1", boot)
                    self.assertIn('Items[{id:"minecraft:sugar",count:6}]', boot)
                    self.assertIn('nbt={Item:{id:"minecraft:glass_bottle",count:1}}', boot)
                    self.assertIn(r"^Test passed\. Count: 1$", boot)
        result = row["result"]
        for change in (dict(product=["minecraft:sugar", 5]), dict(path="Items\nstop"),
                       dict(overflow=["minecraft:glass_bottle", 0]), dict(slot=True),
                       dict(ready=result["ready"] * 2), dict(settled=result["ready"]),
                       dict(settled=[[14, "minecraft:air", 0]])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | {"result": result | change})
        with self.assertRaises(ValueError):
            port_recovery.render(row | {"open": "cmd say hello\nstart-crash host_after_transfer_commit"})

    def test_delivery_conserves_the_source_and_one_payout(self):
        spec = TESTS / "fixtures/sophisticated-storage-feeding-return.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 11)
        for path, body in cases.items():
            setup, *boots = body.decode().rsplit("\nstart\n", 2)
            committed = not path.endswith("-before-transfer-commit.txt")
            overflow = "-overflow-" in path
            self.assertEqual(setup.count(row["trigger"]), 1)
            self.assertEqual("give tester minecraft:cobblestone 2304" in setup, overflow)
            for boot in boots:
                self.assertNotIn(row["trigger"], boot)
                self.assertIn(row["after" if committed else "before"].strip(), boot)
                self.assertEqual('nbt={Item:{id:"minecraft:bowl",count:1}}' in boot, committed and overflow)
                self.assertEqual("^Found 1 matching item" in boot, committed and not overflow)
                self.assertEqual("No items were found on player tester" in boot, not committed or overflow)
                self.assertEqual("unless entity @e[type=minecraft:item," in boot, not committed or not overflow)
        for change in (dict(count=True), dict(item="minecraft:cobblestone"), dict(pos=[0, 2]),
                       dict(item="minecraft:bowl\nstop"), dict(count=0)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | {"delivery": row["delivery"] | change})
        with self.assertRaises(ValueError):
            port_recovery.render(row | {"before": row["after"]})

    def test_guarded_delivery_injects_only_cross_owner_crashes(self):
        spec = TESTS / "fixtures/cmr-cooler-spawner.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 10)
        for path, raw in cases.items():
            action, first, second = raw.decode().rsplit("\nstart\n", 2)
            self.assertEqual(action.count("bot use "), 1)
            overflow = "-overflow-" in path
            before = path.endswith("-before-transfer-commit.txt")
            self.assertEqual("start-crash " in action, not path.endswith("-normal.txt"))
            if not overflow:
                self.assertNotIn("start-crash", action)
            for boot in (first, second):
                self.assertNotIn("bot use ", boot)
                self.assertIn("if block 1031 201 1026 minecraft:spawner", boot)
                if "-hand-" in path:
                    self.assertIn('Slot:-106b,id:"cmr:snowman_cooler",count:1', boot)
                else:
                    count = 2 if before else 1
                    self.assertIn(f'Slot:-106b,id:"cmr:empty_snowman_cooler",count:{count}', boot)
                if "-merge-" in path:
                    self.assertIn('Slot:8b,id:"cmr:snowman_cooler",count:2', boot)
                if overflow:
                    self.assertIn("^Found 2304 matching item", boot)
                    self.assertIn("No items were found on player tester && clear tester cmr:snowman_cooler", boot)
                    self.assertEqual('Item:{id:"cmr:snowman_cooler",count:1}' in boot, not before)
                    self.assertEqual("unless entity @e[type=minecraft:item" in boot, before)

    def test_guarded_delivery_requires_one_real_held_debit_and_safe_target(self):
        spec = TESTS / "fixtures/cmr-cooler-spawner.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        for block in (False, None, "minecraft:air", "minecraft:cave_air", "minecraft:void_air",
                      "spawner", "x:y\nstop", "x:y run say hi"):
            with self.subTest(block=block), self.assertRaises(ValueError):
                port_recovery.render(row | {"delivery": row["delivery"] | {"unchanged_block": block}})
        with self.assertRaises(ValueError):
            port_recovery.render(row | {"before": "await-cmd 1 ok && list", "after": "await-cmd 2 ok && list"})
        delivery = row["delivery"] | {"offhand": False, "unchanged_block": "example:pedestal"}
        other = port_recovery.render(row | {"delivery": delivery})
        body = other["cmr-cooler-spawner-overflow-before-transfer-commit.txt"].decode()
        self.assertIn("if block 1031 201 1026 example:pedestal", body)
        self.assertIn("^Found 2240 matching item", body)
        for key in ("held", "offhand"):
            del delivery[key]
        with self.assertRaises(ValueError):
            port_recovery.render(row | {"delivery": delivery})

    def test_delivery_replays_hand_debit_with_the_payout(self):
        spec = TESTS / "fixtures/create-fluid-hatch.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 11)
        for path, body in cases.items():
            setup, *boots = body.decode().rsplit("\nstart\n", 2)
            self.assertEqual(setup.count("with minecraft:bucket 2"), 1)
            self.assertEqual(setup.count(row["trigger"]), 1)
            committed = not path.endswith("-before-transfer-commit.txt")
            count = 1 if committed else 2
            for boot in boots:
                self.assertIn(f'Slot:0b,id:"minecraft:bucket",count:{count}', boot)
                self.assertIn(f"^Found {count} matching item && clear tester minecraft:bucket 0", boot)
                self.assertEqual("^Found 2240 matching item" in boot, "-overflow-" in path)
                self.assertIn(row["after" if committed else "before"].strip(), boot)
        for held in ("minecraft:air", "minecraft:cobblestone", "minecraft:water_bucket",
                     "minecraft:bucket\nstop", 1):
            with self.subTest(held=held), self.assertRaises(ValueError):
                port_recovery.render(row | {"delivery": row["delivery"] | dict(held=held)})

    def test_delivery_checks_offhand_without_reducing_inventory_capacity(self):
        spec = TESTS / "fixtures/cmr-cooler-capture.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 15)
        for path, body in cases.items():
            setup, *boots = body.decode().rsplit("\nstart\n", 2)
            self.assertEqual(len(boots), 2)
            self.assertEqual(setup.count(row["trigger"].strip()), 1)
            self.assertNotIn("bot hotbar 0", setup)
            overflow = "-overflow-" in path
            in_hand = "-hand-" in path
            count = 1 if in_hand else 2
            self.assertIn(f"weapon.offhand with cmr:empty_snowman_cooler {count}", setup)
            self.assertEqual("cmd give tester minecraft:cobblestone 2304" in setup, overflow)
            committed = not path.endswith("-before-transfer-commit.txt")
            for boot in boots:
                self.assertIn(row["after" if committed else "before"].strip(), boot)
                self.assertEqual("^Found 2304 matching item" in boot, overflow)
                held = "snowman_cooler" if committed and in_hand else "empty_snowman_cooler"
                remaining = 1 if committed else count
                self.assertIn(f'Slot:-106b,id:"cmr:{held}",count:{remaining}', boot)
                self.assertIn(f"^Found {remaining} matching item && clear tester cmr:{held} 0", boot)
                self.assertEqual('Item:{id:"cmr:snowman_cooler",count:1}' in boot, committed and overflow)
                self.assertEqual("^Found 1 matching item && clear tester cmr:snowman_cooler 0" in boot,
                                 committed and not overflow)

        for value in ("true", 1, None):
            with self.assertRaises(ValueError):
                port_recovery.render(row | {"delivery": row["delivery"] | dict(offhand=value)})
        row["delivery"]["modes"] = ["overflow"]
        del row["delivery"]["held"]
        with self.assertRaises(ValueError):
            port_recovery.render(row)

    def test_delivery_limit_preserves_residual_components_and_native_single(self):
        spec = TESTS / "fixtures/cmr-cooler-powder.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 19)
        for name, raw in cases.items():
            setup, *boots = raw.decode().rsplit("\nstart\n", 2)
            self.assertEqual(len(boots), 2)
            single = "-hand-" in name
            committed = not name.endswith("-before-transfer-commit.txt")
            self.assertEqual("powder_snow_bucket[minecraft:max_stack_size=2] 2" in setup, not single)
            self.assertEqual(setup.count(row["trigger"]), 1)
            for boot in boots:
                self.assertIn(row["after" if committed else "before"].strip(), boot)
                if single:
                    self.assertNotIn("max_stack_size", boot)
                    item = "bucket" if committed else "powder_snow_bucket"
                    self.assertIn(f'Slot:-106b,id:"minecraft:{item}",count:1', boot)
                else:
                    count = 1 if committed else 2
                    self.assertIn(f'Slot:-106b,id:"minecraft:powder_snow_bucket",count:{count},'
                                  'components:{"minecraft:max_stack_size":2}', boot)
        for value in (None, True, 1, 100, "2", 3.0):
            with self.assertRaises(ValueError):
                port_recovery.render(row | {"delivery": row["delivery"] | dict(held_limit=value)})
        row["delivery"]["modes"] = ["hand"]
        with self.assertRaises(ValueError):
            port_recovery.render(row)

    def test_marked_player_debits_check_only_nonempty_slot_images(self):
        spec = TESTS / "fixtures/cmr-cooler-cake.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        for name, raw in cases.items():
            setup, *boots = raw.decode().rsplit("\nstart\n", 2)
            self.assertEqual(setup.count("bot use "), 1)
            committed = not name.endswith("-before-transfer-commit.txt")
            for boot in boots:
                self.assertIn(row["after" if committed else "before"].strip(), boot)
                count = 1 if committed else 2
                self.assertIn(f'Slot:0b,id:"cmr:frozen_cake",count:{count},'
                              'components:{"minecraft:custom_data":{Marker:77}}', boot)
        item = row["player_items"][0]
        empty = port_recovery.player_item_checks([item | dict(after=0)])["after"]
        self.assertIn("unless data entity tester Inventory[{Slot:0b}]", empty)
        self.assertNotIn("Marker", empty)
        for value in (None, True, "77", 2**31, -(2**31)-1):
            with self.assertRaises(ValueError):
                port_recovery.player_item_checks([item | dict(marker=value)])
        with self.assertRaises(ValueError):
            port_recovery.player_item_checks([item | dict(before=0, after=0)])
        del item["slot"]
        with self.assertRaises(ValueError):
            port_recovery.player_item_checks([item])

    def test_delivery_checks_hand_replacement_and_existing_stack_across_replay(self):
        row = tomllib.loads((TESTS / "fixtures/cei-blaze-fuel.toml").read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 19)
        for path, body in cases.items():
            setup, *boots = body.decode().rsplit("\nstart\n", 2)
            committed = not path.endswith("-before-transfer-commit.txt")
            if "-hand-" in path:
                self.assertIn("hotbar.0 with minecraft:experience_bottle 1", setup)
                for boot in boots:
                    item = "glass_bottle" if committed else "experience_bottle"
                    self.assertIn(f'Slot:0b,id:"minecraft:{item}",count:1', boot)
                    self.assertEqual("No items were found on player tester && clear tester minecraft:experience_bottle" in boot,
                                     committed)
            if "-merge-" in path:
                self.assertIn("hotbar.8 with minecraft:glass_bottle 1", setup)
                for boot in boots:
                    total = 2 if committed else 1
                    self.assertIn(f'Slot:8b,id:"minecraft:glass_bottle",count:{total}', boot)
                    self.assertIn(f"^Found {total} matching item && clear tester minecraft:glass_bottle 0", boot)
        for modes in ([], ["invalid"], ["hand", "hand"], "merge"):
            with self.assertRaises(ValueError):
                port_recovery.render(row | {"delivery": row["delivery"] | dict(modes=modes)})
        del row["delivery"]["held"]
        with self.assertRaises(ValueError):
            port_recovery.render(row)

    def test_portable_action_replays_the_transfer_without_reopening_during_injection(self):
        spec = TESTS / "fixtures/sophisticated-backpacks-provider.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 8)
        for name, raw in cases.items():
            setup, action = raw.decode().split("cmd save-all flush")
            push = "-push-" in name
            self.assertIn("deposit_upgrade" if push else "restock_upgrade", setup)
            trigger, *boots = action.rsplit("\nstart\n", 2)
            self.assertEqual(len(boots), 2)
            self.assertEqual(trigger.count("bot action sophisticatedbackpacks:inventory_interaction pressed"), 1)
            self.assertNotIn("bot use-item", trigger.partition("bot action")[0])
            stored = push != ("before-transfer-commit" in name)
            for boot in boots:
                self.assertIn("if block 1024 101 1024 sophisticatedstorage:barrel", boot)
                self.assertIn("unless entity @e[type=minecraft:item", boot)
                self.assertIn("Found 1 matching item && clear tester sophisticatedbackpacks:netherite_backpack 0", boot)
                self.assertIn("No items were found on player tester && clear tester minecraft:diamond 0", boot)
                if stored:
                    self.assertIn('count:7,components:{"minecraft:custom_data":{Marker:204}}', boot)
                    self.assertIn("slot 0 minecraft:air 0", boot)
                else:
                    self.assertIn("unless data block 1024 101 1024 Items[0]", boot)
                    self.assertIn("slot 0 minecraft:diamond 7", boot)
        for edit in (dict(slot=54), dict(menu=True), dict(count=0), dict(push="m:x\nstop"),
                     dict(action="demo:act\nbot quit"), dict(carrier="minecraft:diamond")):
            with self.subTest(edit=edit), self.assertRaises(ValueError):
                port_recovery.render(dict(row, portable=row["portable"] | edit))

    def test_menu_recovery_reverses_ownership_on_take(self):
        spec = TESTS / "fixtures/storagenetwork-upgrade-rack.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 8)
        for direction, index in (("insert", 81), ("take", 21)):
            for point in ("before", "after"):
                body = cases[f"{row['name']}-{direction}-{point}-transfer-commit.txt"].decode()
                trigger, *boots = body.split("start-crash ")[1].split("\nstart\n")
                self.assertEqual(trigger.count("bot inventory-click"), 1)
                self.assertIn(f"bot inventory-click {index} shift-left", trigger)
                self.assertEqual(len(boots), 2)
                for boot in boots:
                    stored = (point == "after") == (direction == "insert")
                    self.assertEqual("unless data block 4 150 4 storagenetwork_filter.upgrades[1]" in boot, stored)
                    self.assertEqual("if data entity tester Inventory" in boot, not stored)
                    self.assertIn("Marker:47", boot)
        for change in (dict(slot=54), dict(hotbar=True), dict(path="unsafe\nstop"), dict(marker=1.5)):
            with self.assertRaises(ValueError):
                port_recovery.render(row | {"menu": row["menu"] | change})

    def test_fluid_cell_recovers_before_carrier_and_pays_once(self):
        spec = TESTS / "fixtures/sophisticated-backpacks-cauldron-pump.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        for path, body in cases.items():
            _, first = body.decode().split("\nstart frozen\n")
            probe, settled = first.split("\nstart\n")
            retry = path.endswith("-before-transfer-commit.txt")
            state = "minecraft:water_cauldron[level=3]" if retry else "minecraft:cauldron"
            self.assertLess(probe.index(f"if block 1025 100 1026 {state}"), probe.index("cmd tick unfreeze"))
            self.assertLess(probe.index("cmd tick unfreeze"), probe.index("botstart tester"))
            self.assertEqual(probe.count(row["trigger"]), int(retry))
            self.assertEqual(probe.count("bot inventory-click 13 left"), 2)
            self.assertIn("slot 82 minecraft:water_bucket 1", probe)
            self.assertNotIn("inventory-click", settled)
            for boot in (probe, settled):
                self.assertIn("if block 1025 100 1026 minecraft:cauldron", boot)
                for item in ("minecraft:bucket", "minecraft:water_bucket"):
                    self.assertIn(f"Found 1 matching item && clear tester {item} 0", boot)

    def test_fluid_cell_rejects_ambiguous_probes_and_injected_steps(self):
        spec = TESTS / "fixtures/sophisticated-backpacks-cauldron-pump.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cfg = row["fluid_cell"]
        for change in (dict(empty=cfg["filled"]), dict(filled="minecraft:air"),
                       dict(first_slot=cfg["second_slot"]), dict(payout_slot=True),
                       dict(gauge_slot=-1), dict(gauge_slot=128), dict(invalid=True),
                       dict(cell=dict(cfg["cell"], before=cfg["cell"]["after"]))):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(dict(row, fluid_cell=dict(cfg, **change)))
        for change in (dict(open="bot use-item main\nstop"), dict(trigger=""), dict(prepare=False)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(dict(row, **change))

    def test_hopper_replay_observes_the_decision_before_draining(self):
        spec = TESTS / "fixtures/sophisticated-backpacks-hopper.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 8)
        for direction in ("push", "pull"):
            for point in ("before", "after"):
                body = cases[f"{row['name']}-{direction}-{point}-transfer-commit.txt"].decode()
                first, second = body.split("\nstart frozen\n")[1].split("\nstart\n")
                frozen, live = first.split("cmd tick unfreeze\n")
                self.assertIn("if loaded 1025 101 1026", frozen)
                self.assertEqual("count:1," in frozen, direction == "push" and point == "before")
                self.assertEqual("count:3," in frozen, direction == "pull" and point == "after")
                for observation in (live, second):
                    self.assertIn('count:3,components:{"minecraft:custom_data":{Marker:204}}', observation)
                    self.assertIn("unless data block 1025 102 1026 Items[0]", observation)
                    self.assertIn("unless data block 1025 100 1026 Items[1]", observation)
        for change in (dict(marker=True), dict(item="a:b\nstop"), dict(pos=[0, 1]), dict(block="bad id")):
            with self.assertRaises(ValueError):
                port_recovery.render(row | {"hopper": row["hopper"] | change})
        with self.assertRaises(ValueError):
            port_recovery.render(row | {"prepare": "start-crash host_after_transfer_commit"})

    def test_machine_retries_after_observing_exact_debits(self):
        spec = TESTS / "fixtures/cei-printer-schematic.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 7)
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        body = cases["cei-printer-schematic-before-transfer-commit.txt"].decode()
        self.assertIn("recover-crash host_before_transfer_commit\nawait-crash 60\n", body)
        frozen, done = body.split("start frozen\n")[1].split("cmd tick unfreeze\n")
        self.assertIn('empty_schematic",count:2', frozen)
        self.assertIn('ink",amount:19', frozen)
        self.assertIn("unless entity @e", frozen)
        self.assertEqual(done.count('ink",amount:9'), 2)
        self.assertEqual(done.count('empty_schematic",count:1'), 2)
        self.assertEqual(done.count("PrintingTemplate{"), 2)
        self.assertEqual(done.count('nbt={Item:{id:"create:schematic",count:1,components:'), 2)

    def test_belt_keeps_remainder_separate_from_the_leading_product(self):
        spec = TESTS / "fixtures/cei-printer-belt.toml"
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        body = cases["cei-printer-belt-before-transfer-commit.txt"].decode()
        frozen, done = body.split("start frozen\n")[1].split("cmd tick unfreeze\n")
        self.assertIn('Inventory.Items[0].Item{id:"create:empty_schematic",count:2}', frozen)
        self.assertIn("unless data block 1025 100 1024 Inventory.Items[1].Item", frozen)
        self.assertEqual(done.count('Inventory.Items[1].Item{id:"create:empty_schematic",count:1}'), 2)
        self.assertEqual(done.count('Inventory.Items[0].Item{id:"create:schematic",count:1,'), 2)
        source = row["machine"]["inputs"][0]
        for change in (dict(consume=2), dict(remainder_path=source["path"]),
                       dict(remainder_path="Items[1]\nstop"), dict(remainder_path=None)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                machine = row["machine"] | {"inputs": [source | change]}
                port_recovery.render(row | {"machine": machine})

    def test_machine_allows_in_place_results_but_refuses_ambiguous_destinations(self):
        source = {"pos": [1, 50, 1], "path": "Stack", "id": "minecraft:sand", "count": 1}
        product = source | {"id": "minecraft:glass"}
        byproduct = product | {"path": "Extras[0]", "id": "minecraft:bowl"}
        machine = {"inputs": [source], "outputs": [product, byproduct]}
        row = {"name": "furnace", "mods": ["example"], "prepare": "cmd tick freeze"}
        cases = port_recovery.render(row | {"machine": machine})
        self.assertEqual(len(cases), 4)
        body = cases["furnace-normal.txt"].decode()
        self.assertIn('Stack{id:"minecraft:sand",count:1} unless data block 1 50 1 Extras[0]', body)
        self.assertIn('Stack{id:"minecraft:glass",count:1} if data block 1 50 1 Extras[0]{id:"minecraft:bowl"', body)
        for change in ({"inputs": [source | {"count": 2, "consume": 1}]},
                       {"inputs": [source | {"consume": 0}]}, {"catalysts": [source]},
                       {"outputs": [product, product]}, {"inputs": [source | {"consume": 2}]},
                       {"outputs": [product | {"path": "Other\nstop"}]}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | {"machine": machine | change})

    def test_transfer_keeps_rejected_stack_and_merges_marked_items_once(self):
        spec = TESTS / "fixtures/sophisticated-storage-hopper-tag-merge.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        for name, raw in cases.items():
            frozen, done = raw.decode().split("start frozen\n")[1].split("cmd tick unfreeze\n")
            precommit = "before-transfer-commit" in name
            for phase, pending, checks in ((frozen, precommit, 1), (done, False, 2)):
                self.assertIn('Items[{Slot:0b,id:"minecraft:stone",count:2}]', phase)
                self.assertIn('tag_keys:["minecraft:planks"]', phase)
                self.assertIn("unless data block 1025 100 1025 Items[1]", phase)
                boundary = f"unless data block 1025 101 1025 Items[{2 if pending else 1}]"
                self.assertEqual(phase.count(boundary), checks)
                self.assertIn('Items[{Slot:0b,id:"minecraft:oak_planks",count:'
                              + ('2' if pending else '5') + ',components:{"minecraft:custom_data":{Marker:2091}}}]',
                              phase)
                if pending:
                    self.assertIn('Items[{Slot:1b,id:"minecraft:oak_planks",count:3,', phase)
                else:
                    self.assertIn("unless data block 1025 101 1025 Items[{Slot:1b}]", phase)
            self.assertEqual(done.count('id:"minecraft:oak_planks",count:5'), 2)

    def test_transfer_supports_partial_debits_and_distinct_empty_destinations(self):
        source = {"pos": [1, 50, 1], "id": "minecraft:iron_ingot",
                  "path": "Items", "slot": 8, "count": 7, "consume": 2,
                  "to": {"pos": [1, 50, 1], "path": "Items", "slot": 1}}
        fluid = {"pos": [1, 50, 2], "id": "minecraft:water", "amount": 500, "consume": 250,
                 "path": "Tank.Fluid", "to": {"pos": [1, 50, 3], "path": "Fluid", "existing": 100}}
        row = {"name": "pump", "mods": ["example"], "prepare": "cmd tick freeze",
               "machine": {"transfers": [source, fluid]}}
        body = port_recovery.render(row)["pump-normal.txt"].decode()
        self.assertIn("unless data block 1 50 1 Items[{Slot:1b}]", body)
        self.assertIn('Items[{Slot:8b,id:"minecraft:iron_ingot",count:5}]', body)
        self.assertIn('Items[{Slot:1b,id:"minecraft:iron_ingot",count:2}]', body)
        self.assertIn('Tank.Fluid{id:"minecraft:water",amount:250}', body)
        self.assertIn('block 1 50 3 Fluid{id:"minecraft:water",amount:350}', body)

    def test_exact_slots_check_occupied_entries_not_highest_slot(self):
        dst = {"pos": [1, 49, 1], "path": "Items", "slot": 0}
        src = {"pos": [1, 50, 1], "id": "minecraft:stone", "count": 3, "path": "Items", "slot": 26, "to": dst}
        row = {"name": "push", "mods": ["example"], "prepare": "cmd tick freeze"}

        def build(**options):
            return port_recovery.render(row | {"machine": {"transfers": [src], "exact_slots": True} | options})

        body = build()["push-normal.txt"].decode()
        self.assertIn("unless data block 1 50 1 Items[1] unless data block 1 49 1 Items[0]", body)
        self.assertIn("unless data block 1 50 1 Items[0] unless data block 1 49 1 Items[1]", body)
        self.assertNotIn("unless data block 1 50 1 Items[0]", build(exact_slots=False)["push-normal.txt"].decode())
        local = src | {"to": dst | {"pos": src["pos"]}, "consume": 1}
        body = build(transfers=[local])["push-normal.txt"].decode()
        self.assertIn("unless data block 1 50 1 Items[2]", body)
        for path in ("Items", "Items[0]"):
            alias = {"pos": src["pos"], "path": path, "id": "minecraft:dirt", "count": 1}
            with self.subTest(path=path), self.assertRaises(ValueError):
                build(catalysts=[alias])
        with self.assertRaises(ValueError):
            build(exact_slots=1)
        with self.assertRaises(ValueError):
            build(transfers=[{"pos": src["pos"], "path": "Tank", "id": "minecraft:water", "amount": 250,
                              "to": {"pos": dst["pos"], "path": "Tank"}}])

    def test_transfer_rejects_ambiguous_slots_and_invalid_balances(self):
        dst = {"pos": [1, 49, 1], "path": "Items", "slot": 0}
        src = {"pos": [1, 50, 1], "path": "Items", "slot": 4}
        transfer = src | {"id": "minecraft:stone", "count": 3, "to": dst}
        row = {"name": "push", "mods": ["example"], "prepare": "cmd tick freeze"}
        for change in (dict(slot=True), dict(slot=-1), dict(slot=128), dict(path="Items[4]"),
                       dict(consume=4), dict(to=src), dict(to={}), dict(to=dst | {"existing": -1}),
                       dict(to=dst | {"existing": True}), dict(to=dst | {"existing": 97}),
                       dict(to=dst | {"count": 1}), dict(to=dst | {"id": "minecraft:diamond"}),
                       dict(to=dst | {"path": "Items\nstop"}), dict(remainder_path="Other")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | {"machine": {"transfers": [transfer | change]}})
        for transfers in (None, {}, [], [None], [transfer, transfer]):
            with self.subTest(transfers=transfers), self.assertRaises(ValueError):
                port_recovery.render(row | {"machine": {"transfers": transfers}})

    def test_deployed_pair_and_unchanged_carrier_recover_together(self):
        spec = TESTS / "fixtures/sophisticated-backpacks-deploy.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 4)
        for name, raw in cases.items():
            precommit = "before-transfer-commit" in name
            for boot in raw.decode().rsplit("\nstart\n", 2)[1:]:
                self.assertIn("if block 3005 300 3005 sophisticatedbackpacks:netherite_backpack_block", boot)
                if precommit:
                    self.assertIn("if block 3005 300 3004 minecraft:air", boot)
                    self.assertIn("if block 3005 300 3003 minecraft:air", boot)
                    self.assertNotIn("part=head", boot)
                else:
                    self.assertIn("part=head,occupied=false", boot)
                    self.assertIn("part=foot,occupied=false", boot)
                    self.assertNotIn("minecraft:air", boot)
        carrier, head, _ = row["cells"]
        for cells in ([carrier], [head, head], [dict(head, pos=[0, True, 0])],
                      [dict(head, after="demo:bag\ncmd stop")], [dict(head, before="air")]):
            with self.subTest(cells=cells), self.assertRaises(ValueError):
                port_recovery.render(row | {"cells": cells})

    def test_carried_placement_observes_slot_and_global_count_on_both_boots(self):
        spec = TESTS / "fixtures/sophisticated-backpacks-deploy-carried.toml"
        row = tomllib.loads(spec.read_text(encoding="utf-8"))
        cases = port_recovery.render(row)
        self.assertEqual(len(cases), 8)
        for name, raw in cases.items():
            reverse = "-reverse-" in name
            carried = ("before-transfer-commit" in name) != reverse
            body = raw.decode()
            if reverse:
                setup, action = body.split("cmd save-all flush")
                self.assertIn("bot inventory-click 10 left", setup)
                self.assertNotIn("bot input sneak", setup)
                self.assertIn("bot input sneak", action)
            for boot in body.rsplit("\nstart\n", 2)[1:]:
                self.assertEqual(boot.count("botstart tester"), 1)
                self.assertEqual(boot.count("bot quit"), 1)
                if carried:
                    self.assertIn("Found 1 matching item && clear tester sophisticatedbackpacks:netherite_backpack 0", boot)
                    self.assertIn('Inventory[{Slot:0b,id:"sophisticatedbackpacks:netherite_backpack",count:1}]', boot)
                    self.assertIn("if block 3005 300 3005 minecraft:air", boot)
                else:
                    self.assertIn("No items were found on player tester && clear tester", boot)
                    self.assertIn("unless data entity tester Inventory[{Slot:0b}]", boot)
                    self.assertIn("part=head,occupied=false", boot)
                    self.assertIn("part=foot,occupied=false", boot)
        for change in ({"reverse_trigger": "start"}, {"reverse_trigger": ""}, {"resume": True}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | change)
        item, = row["player_items"]
        for items in ([], [item, item], [item, dict(item, item="demo:other")],
                      [dict(item, item="demo:bag\ncmd stop")], [dict(item, slot=True)],
                      [dict(item, slot=36)], [dict(item, before=100)], [dict(item, after=-1)]):
            with self.subTest(items=items), self.assertRaises(ValueError):
                port_recovery.render(row | {"player_items": items})

    def test_balances_and_automatic_retry(self):
        for kind in ("stationary", "mounted"):
            spec = TESTS / f"fixtures/create-new-age-{kind}-transfer.toml"
            self.assertEqual(port_recovery.generate(spec, TESTS / "scenarios", False), [])
        mounted = TESTS / "fixtures/create-new-age-mounted-transfer.toml"
        cases = port_recovery.render(tomllib.loads(mounted.read_text(encoding="utf-8")))
        first, second = cases["create-new-age-mounted-transfer-before-transfer-commit.txt"].decode().rsplit("\nstart\n", 2)[1:]
        frozen, retry = first.split("\ncmd tick unfreeze\n")
        self.assertTrue(frozen.startswith("cmd tick freeze\n"))
        self.assertIn("block data: 5000L$", frozen)
        self.assertIn("block data: 1999000$", frozen)
        for observation in (retry, second):
            self.assertIn("block data: 4000L$", observation)
            self.assertIn("block data: 2000000$", observation)
            self.assertNotIn("block data: 5000L$", observation)

    def test_balances_reject_loss_aliases_and_malformed_queries(self):
        a = dict(pos=[1, 2, 3], path="Stored", before=8, after=4)
        b = dict(pos=[4, 5, 6], path="Body[].Data.Energy", before=2, after=6)
        for change in (dict(after=5), dict(after=7), dict(pos=a["pos"], path=a["path"]),
                       dict(path="Energy\nstop"), dict(type="short"), dict(before=True),
                       dict(pos=[0, 1]), dict(after=2**31)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.balance_checks([a, b | change])
        with self.assertRaises(ValueError):
            port_recovery.balance_checks([a | dict(after=8), b | dict(after=2)])

    def test_invalid_actions_and_names_are_refused(self):
        row = tomllib.loads(GRID.read_text(encoding="utf-8"))
        for change in ({"name": "../grid"}, {"mods": ["../untrusted"]}, {"drop": "yes"},
                       {"names": {"host_after_drop_retirement": "missing"}},
                       {"names": {"normal": "before-transfer-commit"}},
                       {"trigger": "cmd save-all\n  start-crash host_after_transfer_commit"},
                       {"before": "cmd say looks good"}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(row | change)

    def test_all_outputs_checked_before_any_write(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "fixture.toml"
            source.write_bytes(GRID.read_bytes())
            names = port_recovery.generate(source, root, False)
            self.assertTrue(names)
            self.assertFalse(any(root.glob("*.txt")))
            port_recovery.generate(source, root, True)
            manual = root / "refinedstorage-grid-external-before-transfer-retirement.txt"
            original = manual.read_bytes()
            source.write_text(source.read_text(encoding="utf-8").replace("Marker:47", "Marker:92"), encoding="utf-8")
            for data in (b"manual\n", original + b"# important local test\n"):
                manual.write_bytes(data)
                with self.assertRaisesRegex(ValueError, "manual or edited"):
                    port_recovery.generate(source, root, True)
                self.assertEqual(manual.read_bytes(), data)
                self.assertEqual(port_recovery.generate(source, root, False), names)
            manual.write_bytes(original.replace(b"\n", b"\r\n"))
            self.assertEqual(port_recovery.generate(source, root, True), names)
            self.assertEqual(port_recovery.generate(source, root, False), [])
