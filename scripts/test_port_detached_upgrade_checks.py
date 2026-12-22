"""Check the observation oracle against one modeled donor, never game output."""

import io
import json
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

import port_detached_upgrade_checks as oracle

DONOR = "sample:detached_drawer"
COPPER = "sample:copper_upgrade"
IRON = "sample:iron_upgrade"
CASE = dict(
    source={**dict.fromkeys(oracle.SOURCE - {"serializer"}, "a" * 64), "serializer": "sample:upgrade"},
    drawer=DONOR, grid=[DONOR, COPPER], base_stack_storage=1, units_per_slot=32,
    state=dict(storage_mult=96, stored_item="minecraft:gold_ingot", stored_count=37,
               heavy=True, donor_marker=True),
    upgrade_factors={COPPER: 4, IRON: 8}, foreign_items=["minecraft:dirt"],
)
UPGRADED = dict(item=DONOR, storage_mult=224, tooltip_stack_limit=96, stored_item="minecraft:gold_ingot",
                stored_count=37, heavy=True, donor_marker=True)
RESET = dict(item=DONOR, storage_mult=96, tooltip_stack_limit=96, stored_item=None,
             stored_count=0, heavy=False, donor_marker=False)


class DetachedUpgradeChecks(unittest.TestCase):
    def test_copied_donor_persistence_and_tooltip_are_separate(self):
        expected = dict(accepted=True, result=UPGRADED)
        self.assertEqual(oracle.projected(CASE), expected)
        self.assertIsNone(oracle.verify(CASE, expected))
        different = CASE | {"grid": [None, IRON, COPPER, DONOR], "base_stack_storage": 2}
        amounts = oracle.projected(different)["result"]
        self.assertEqual(amounts["storage_mult"], 864)
        self.assertEqual(amounts["tooltip_stack_limit"], 96)
        for change in (dict(storage_mult=96), dict(tooltip_stack_limit=224), dict(stored_count=36),
                       dict(donor_marker=False), dict(heavy=1), dict(stored_item="minecraft:iron_ingot")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                oracle.verify(CASE, dict(accepted=True, result=UPGRADED | change))

    def test_no_upgrade_preserves_capacity_but_returns_fresh_empty_donor(self):
        reset = CASE | {"grid": [None, DONOR]}
        self.assertEqual(oracle.projected(reset), dict(accepted=True, result=RESET))
        with self.assertRaises(ValueError):
            oracle.verify(reset, dict(accepted=True, result=RESET | {"donor_marker": True}))

    def test_duplicate_drawer_missing_drawer_and_foreign_item_refuse(self):
        for grid in ([DONOR, DONOR], [None, COPPER], [DONOR, COPPER, "minecraft:dirt"]):
            with self.subTest(grid=grid):
                case = CASE | {"grid": grid}
                self.assertEqual(oracle.projected(case), dict(accepted=False, result=None))
                with self.assertRaises(ValueError):
                    oracle.verify(case, dict(accepted=True, result=UPGRADED))

    def test_no_runtime_or_wrapping_assumption(self):
        for change in ({"grid": [DONOR]}, {"grid": [DONOR, "another_mod:unreviewed"]},
                       {"foreign_items": [COPPER]}, {"foreign_items": ["minecraft:dirt", "minecraft:dirt"]},
                       {"units_per_slot": True},
                       {"base_stack_storage": oracle.MAX_I32}, {"upgrade_factors": {}},
                       {"state": CASE["state"] | {"stored_count": 0}},
                       {"state": CASE["state"] | {"donor_marker": False}},
                       {"upgrade_factors": {DONOR: 4}},
                       {"source": CASE["source"] | {"data_class": "unsealed"}}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                oracle.projected(CASE | change)

    def test_cli_prints_expected_or_verifies_explicit_observation(self):
        doc = json.dumps(CASE).encode()
        observed = json.dumps(dict(accepted=True, result=UPGRADED)).encode()
        with patch.object(oracle.Path, "open", side_effect=[io.BytesIO(doc), io.BytesIO(observed)]):
            with redirect_stdout(io.StringIO()) as result:
                oracle.main(["case.json", "--observed", "observation.json"])
        self.assertEqual(json.loads(result.getvalue())["result"], UPGRADED)
        for raw in (b" " * (oracle.MAX_BYTES + 1), b'{"grid":[],"grid":[]}'):
            with self.subTest(raw=raw[:32]), patch.object(oracle.Path, "open", return_value=io.BytesIO(raw)):
                with self.assertRaises(ValueError):
                    oracle.read(oracle.Path("case.json"))
