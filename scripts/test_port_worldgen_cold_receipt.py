"""Worldgen persistence must observe the same staged package IDs on each boot."""

import re
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_probe
import port_worldgen


class WorldgenColdReceiptTests(unittest.TestCase):
    def setUp(self):
        self.args = SimpleNamespace(
            sample=[("example:vein", "-16", "4", "1")],
            dimension="minecraft:overworld",
            worldgen_seed=0,
        )
        self.requested = port_worldgen.samples(self.args)
        self.queries = [dict(self.requested[0], states=["minecraft:stone"])]
        self.directory = Path("inert-workspace")
        self.packages = Path("inert-packages")
        self.entries = [{"port": "inert-port", "jar": "inert-source"}]

    def test_actual_verify_requires_matching_target_and_support_on_cold_boot(self):
        # The same port may have several release reports. Other staged
        # packages without selected samples still need their cold load receipt.
        reports = [
            {"package": "native-demo", "checks": self.queries},
            {"package": "native-demo", "checks": []},
            {"package": "other-target", "checks": []},
        ]
        support = ["native-support", "other-support"]
        staged = [self.directory / "mods" / f"{name}.mmc" for name in support]

        def run(name, probe, entries, args, prepare, apply_results, success, *, steps):
            self.assertEqual((name, probe), ("worldgen", port_worldgen.PROBE))
            self.assertIs(entries, self.entries)
            self.assertIs(args, self.args)
            self.assertIs(apply_results, port_worldgen.apply_results)
            self.assertEqual(success, {"persisted", "review"})
            selected, queries = prepare(entries, self.directory, self.packages, None)
            self.assertIs(selected, reports)
            self.assertIs(queries, self.queries)
            return port_probe.scenario(name, selected, len(queries), support,
                                       steps=steps(queries, staged))

        with (patch.object(port_worldgen, "prepare", return_value=(reports, self.queries)) as prepare,
              patch.object(port_probe, "run", side_effect=run)):
            recipe = port_worldgen.verify(self.entries, self.args)
        prepare.assert_called_once_with(self.entries, self.directory, self.packages, self.requested)
        self.assertEqual(self.queries, [dict(self.requested[0], states=["minecraft:stone"])])

        lines = recipe.splitlines()
        boots = [index for index, line in enumerate(lines) if line == "start"]
        self.assertEqual(len(boots), 2)
        # Exact first-boot readiness is retained and reused in the second
        # boot before any force/sample commands, with duplicate IDs removed.
        expected = (r"await-all 30 moddedmc: loaded native-demo\s && "
                    r"moddedmc: loaded other-target\s && "
                    r"moddedmc: loaded native-support\s && "
                    r"moddedmc: loaded other-support\s && "
                    r"moddedmc: registered command /port_check_worldgen\s")
        for boot in boots:
            self.assertEqual(lines[boot + 1], expected)
            self.assertTrue(lines[boot + 2].startswith("cmd gamerule "))
        self.assertEqual(lines.count("cmd execute in minecraft:overworld run port_check_worldgen"), 2)
        self.assertEqual(lines.count("cmd save-all flush"), 1)

        # Model the runner's all-patterns requirement against a single boot's
        # actual marker shape; a probe-only or partial package boot is invalid.
        markers = expected.removeprefix("await-all 30 ").split(" && ")
        receipts = [f"moddedmc: loaded {name} 1.0 from owned/{name}.mmc"
                    for name in ["native-demo", "other-target", *support]]
        receipts.append("moddedmc: registered command /port_check_worldgen (probe)")
        def complete(current_boot):
            return all(any(re.search(marker, line) for line in current_boot) for marker in markers)
        self.assertTrue(complete(receipts))
        self.assertFalse(complete(receipts[-1:]))
        for missing in range(len(receipts)):
            self.assertFalse(complete(receipts[:missing] + receipts[missing + 1:]))

    def test_actual_verify_does_not_fall_back_without_staged_target_names(self):
        def run(name, probe, entries, args, prepare, apply_results, success, *, steps):
            with self.assertRaisesRegex(ValueError, "lacks staged target packages"):
                steps(self.queries, [])
            prepare(entries, self.directory, self.packages, None)
            with self.assertRaisesRegex(ValueError, "lacks staged target packages"):
                steps(self.queries, [])
            return 17

        with (patch.object(port_worldgen, "prepare", return_value=([], self.queries)),
              patch.object(port_probe, "run", side_effect=run)):
            self.assertEqual(port_worldgen.verify(self.entries, self.args), 17)

    def test_standalone_command_builder_keeps_existing_caller_behavior(self):
        steps = port_worldgen.commands(self.queries, [Path("inert-support.mmc")])
        self.assertEqual(steps[steps.index("start") + 1],
                         r"await 30 moddedmc: registered command /port_check_worldgen\s")


if __name__ == "__main__":
    unittest.main()
