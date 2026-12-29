"""Source-only controls for the opt-in Refined Storage energy-gauge scenes."""
import json
from pathlib import Path
import re
import tomllib
import unittest


ROOT = Path(__file__).resolve().parents[1] / "tests/fixtures/refinedstorage-item-energy-gauge"
GRID = (0, 36, "refinedstorage:wireless_grid", "Wireless Grid")
MONITOR = (1, 37, "refinedstorage:wireless_autocrafting_monitor", "Wireless Autocrafting Monitor")
CREATIVE_GRID = (2, 38, "refinedstorage:creative_wireless_grid", "Creative Wireless Grid")
CREATIVE_MONITOR = (3, 39, "refinedstorage:creative_wireless_autocrafting_monitor", "Creative Wireless Autocrafting Monitor")
ORDINARY = (GRID, MONITOR)
CREATIVE = (CREATIVE_GRID, CREATIVE_MONITOR)
RED = {"visible": True, "width": 0, "color": 0xFF0000}
YELLOW = {"visible": True, "width": 7, "color": 0xFFFF00}
GREEN = {"visible": True, "width": 13, "color": 0x00FF00}
ZERO = (("Stored: 0 / 9,000,000,000 (0%)", RED), ("Stored: 0 / ∞ (0%)", RED))
HALF = (("Stored: 4,500,000,000 / 9,000,000,000 (50%)", YELLOW),
        ("Stored: 4,611,686,018,427,387,904 / ∞ (50%)", YELLOW))
FULL = (("Stored: 9,000,000,000 / 9,000,000,000 (100%)", GREEN),
        ("Stored: ∞ / ∞ (100%)", GREEN))
HIDDEN = ((None, False), (None, False))
HALF_LONGS = ("4500000000L", "4611686018427387904L")
FULL_LONGS = ("9000000000L", "9223372036854775807L")


def steps(name):
    return [line for line in (ROOT / name).read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")]


def authored_data(value, marker=None):
    return ('{"refinedstorage:energy":' + value
            + ("" if marker is None else f",Marker:{marker}") + "}")


def observed(lines):
    for index, line in enumerate(lines):
        if not line.startswith("client read_screen "):
            continue
        screen = json.loads(line.removeprefix("client read_screen "))
        slot = screen["bar_slot"]
        assert screen == {"bar_slot": slot, "tooltip_slot": slot, "include_item_properties": True}
        following = lines[index + 1:index + 6]
        assert len(following) == 5
        assert all(value.startswith("client assert_result ") for value in following)
        yield slot, [json.loads(value.removeprefix("client assert_result ")) for value in following]


def expected_observation(item, profile):
    _, slot, key, name = item
    text, bar = profile
    base = f"/slots/{slot}/"
    return slot, [
        {"pointer": base + "item", "equals": "minecraft:compass"},
        {"pointer": base + "properties/model", "equals": key},
        {"pointer": base + "count", "equals": 1},
        {"pointer": base + ("bar/visible" if bar is False else "bar"), "equals": bar},
        {"pointer": base + "tooltip", "equals": [name] if text is None else [name, text]},
    ]


class RefinedStorageEnergyGaugeFixture(unittest.TestCase):
    def test_fresh_configs_and_exact_native_observations(self):
        enabled = steps("enabled.txt")
        disabled = steps("disabled.txt")
        for lines, flag in ((enabled, True), (disabled, False)):
            config = "enabled.toml" if flag else "disabled.toml"
            self.assertEqual(tomllib.loads((ROOT / config).read_text(encoding="utf-8")), {
                "requireEnergy": flag,
                "wirelessGrid": {"energyCapacity": 9_000_000_000},
                "wirelessAutocraftingMonitor": {"energyCapacity": 9_223_372_036_854_775_807},
            })
            self.assertEqual([line for line in lines if line.startswith("config-")], [
                f"config-file {config} refinedstorage/refinedstorage.toml",
            ])
            self.assertEqual(lines.count("start"), 1)
            self.assertEqual(lines[-1], "stop")
            self.assertTrue(lines[-2].startswith("reject-log "))
            self.assertEqual(lines.count('client wait_resource_pack {"required":true,"timeout_ms":60000}'),
                             2 if flag else 1)
            allowed_client = {"join", "reconnect", "wait_resource_pack", "open_screen",
                              "read_screen", "assert_result", "close_screen",
                              "assert_no_render_errors", "disconnect"}
            for line in lines:
                if line.startswith("client "):
                    self.assertIn(line.split()[1], allowed_client)
                elif line.startswith("client-step "):
                    self.assertEqual(line, 'client-step 10 wait_ticks {"ticks":10}')
                elif line.startswith("cmd "):
                    self.assertTrue(line in ("cmd difficulty peaceful", "cmd gamemode survival TestClient")
                                    or line.startswith(("cmd item replace ", "cmd execute ")))
        expected_enabled = []
        for pair, profiles in ((ORDINARY, ZERO), (ORDINARY, ZERO), (ORDINARY, HALF),
                               (ORDINARY, FULL), (ORDINARY, HIDDEN), (CREATIVE, HIDDEN),
                               (ORDINARY, HALF), (ORDINARY, HALF)):
            expected_enabled += [expected_observation(item, profile)
                                 for item, profile in zip(pair, profiles)]
        self.assertEqual(list(observed(enabled)), expected_enabled)
        self.assertEqual(sum(line.startswith("client assert_result ") for line in enabled), 80)
        self.assertEqual(sum(line.startswith("client assert_result ") for line in disabled), 10)
        self.assertEqual(list(observed(disabled)), [
            expected_observation(item, profile) for item, profile in zip(ORDINARY, HIDDEN)
        ])
        self.assertEqual(enabled.count("restart"), 1)
        self.assertNotIn("restart", disabled)
        self.assertEqual(enabled.count('client reconnect {"timeout_ms":60000}'), 1)
        self.assertFalse(any(line.startswith("cmd item replace") for line in enabled[enabled.index("restart"):]))

    def test_all_native_terminal_failures_are_rejected_for_both_configs(self):
        known = (
            "Failed to save",
            "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:",
            "Failed flushing due regions:", "Failed syncing idle regions:",
            "Failed writing Chunk to disk ", "Failed writing region file:",
        )
        for name in ("enabled.txt", "disabled.txt"):
            lines = steps(name)
            pattern = re.compile(lines[-2].removeprefix("reject-log "))
            for marker in known:
                with self.subTest(scene=name, marker=marker):
                    self.assertIsNotNone(pattern.search("12:00:00 ERROR " + marker))
                    self.assertIsNotNone(pattern.search("12:00:00 ERROR " + marker + " xyz"))
            for original in ("PANIC", "Unknown or incomplete command", "Failed to load resource pack"):
                self.assertIsNotNone(pattern.search(original))
            self.assertIsNone(pattern.search("12:00:00 INFO Failed to connect to test client"))
            self.assertIsNone(pattern.search("Failed writing chunk to disk xyz"))
            for warning in ("Failed to flush packet for client 1: closed",
                            "Failed to flush packets for client 1: closed"):
                self.assertIsNone(pattern.search(warning))

    def test_authored_preimages_and_unique_typed_receipts(self):
        enabled = steps("enabled.txt")
        disabled = steps("disabled.txt")
        stages = (
            ("RSG_ENABLED_ABSENT", ORDINARY, (None, None), (None, None)),
            ("RSG_ENABLED_ZERO", ORDINARY, ("0L", "0L"), (None, None)),
            ("RSG_ENABLED_HALF", ORDINARY, HALF_LONGS, (None, None)),
            ("RSG_ENABLED_FULL", ORDINARY, FULL_LONGS, (None, None)),
            ("RSG_ENABLED_INVALID", ORDINARY, ("7", "7"), (None, None)),
            ("RSG_ENABLED_CREATIVE", CREATIVE, HALF_LONGS, (207503, 207504)),
            ("RSG_ENABLED_RETAINED_BEFORE", ORDINARY, HALF_LONGS, (207501, 207502)),
            ("RSG_ENABLED_RETAINED_AFTER", ORDINARY, HALF_LONGS, (207501, 207502)),
        )
        disabled_stage = ("RSG_DISABLED_HALF", ORDINARY, HALF_LONGS, (207501, 207502))
        for scene, cases in ((enabled, stages), (disabled, (disabled_stage,))):
            replacements = []
            commands = []
            for marker, pair, amounts, marks in cases:
                predicates = []
                for item, amount, mark in zip(pair, amounts, marks):
                    index, _, key, _ = item
                    data = None if amount is None else authored_data(amount, mark)
                    suffix = "" if data is None else "[minecraft:custom_data=" + data + "]"
                    if marker != "RSG_ENABLED_RETAINED_AFTER":
                        replacements.append(f"cmd item replace entity TestClient hotbar.{index} with {key}{suffix} 1")
                    slot = f"Slot:{index}b"
                    identity = slot + ',id:"' + key + '",count:1'
                    if data is None:
                        predicates.append("if data entity TestClient Inventory[{" + identity + "}]")
                        predicates.append("unless data entity TestClient Inventory[{" + slot
                                          + '}].components."minecraft:custom_data"."refinedstorage:energy"')
                    else:
                        predicates.append("if data entity TestClient Inventory[{" + identity
                                          + ',components:{"minecraft:custom_data":' + data + "}}]")
                command = "cmd execute " + " ".join(predicates) + " run say " + marker
                commands.append(command)
                self.assertEqual(scene.count(command), 1)
                fence = scene.index(command)
                self.assertEqual(scene[fence + 1], "expect " + marker + "$")
                self.assertTrue(scene[fence + 2].startswith("client read_screen "))
            self.assertEqual([line for line in scene if line.startswith("cmd item replace ")], replacements)
            self.assertEqual([line for line in scene if line.startswith("cmd execute ")], commands)


if __name__ == "__main__":
    unittest.main()
