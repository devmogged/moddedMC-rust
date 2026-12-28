"""Worldgen persistence must observe the same staged package IDs on each boot."""

import re
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import fast_scenario
import port_probe
import port_worldgen


NATIVE_STORAGE_REJECT = (r"reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
                         r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
                         r"|Failed to join map save task during shutdown)")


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

        def run(name, probe, entries, args, prepare, apply_results, success, *, steps, reject_native_stop_errors):
            self.assertTrue(reject_native_stop_errors)
            self.assertEqual((name, probe), ("worldgen", port_worldgen.PROBE))
            self.assertIs(entries, self.entries)
            self.assertIs(args, self.args)
            self.assertIs(apply_results, port_worldgen.apply_results)
            self.assertEqual(success, {"persisted", "review"})
            selected, queries = prepare(entries, self.directory, self.packages, None)
            self.assertIs(selected, reports)
            self.assertIs(queries, self.queries)
            return port_probe.scenario(name, selected, len(queries), support,
                                       steps=steps(queries, staged),
                                       reject_native_stop_errors=reject_native_stop_errors)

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
        save = lines.index("cmd save-all flush")
        self.assertEqual(lines[save:save + 4], ["cmd save-all flush", "await 30 Saved the game", "stop", "start"])
        self.assertEqual(lines[-3:], [
            r"reject-log (?i)ordering cycle|skipping (?:configured|placed) feature|panicked|failed to register",
            "stop", NATIVE_STORAGE_REJECT,
        ])
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(fast_scenario._trailing_reject_start(lines), len(lines) - 1)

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
        def run(name, probe, entries, args, prepare, apply_results, success, *, steps, reject_native_stop_errors):
            self.assertTrue(reject_native_stop_errors)
            with self.assertRaisesRegex(ValueError, "lacks staged target packages"):
                steps(self.queries, [])
            prepare(entries, self.directory, self.packages, None)
            with self.assertRaisesRegex(ValueError, "lacks staged target packages"):
                steps(self.queries, [])
            return 17

        with (patch.object(port_worldgen, "prepare", return_value=([], self.queries)),
              patch.object(port_probe, "run", side_effect=run)):
            self.assertEqual(port_worldgen.verify(self.entries, self.args), 17)

    def test_other_probe_default_recipe_is_unchanged_and_opt_in_is_terminal(self):
        reports = [{"package": "native-demo"}]
        support = ["native-support"]
        steps = ["cmd say inert"]
        default = port_probe.scenario("demo", reports, 1, support, steps=steps)
        self.assertEqual(default, (
            "start\n"
            r"await-all 30 moddedmc: loaded native-demo\s && moddedmc: loaded native-support\s && "
            r"moddedmc: registered command /port_check_demo\s"
            "\ncmd say inert\nstop\n"
        ))
        opted_in = port_probe.scenario("demo", reports, 1, support, steps=steps, reject_native_stop_errors=True)
        self.assertEqual(opted_in, default + NATIVE_STORAGE_REJECT + "\n")

    def test_run_forwards_only_explicit_opt_in(self):
        reports = [{"package": "native-demo"}]
        args = SimpleNamespace(verify_demo=self.packages, select=None, with_package=["native-support"])
        for options in ({}, {"reject_native_stop_errors": True}):
            with self.subTest(options=options):
                prepare = Mock(return_value=(reports, self.queries))
                steps = Mock(return_value=["cmd say inert"])
                # Stop at the actual recipe call, before any workspace write or build.
                with (patch.object(port_probe, "new_workspace", return_value=self.directory),
                      patch.object(port_probe, "stage_package", return_value="inert-staged"),
                      patch.object(port_probe, "scenario", side_effect=RuntimeError("inert recipe boundary")) as recipe):
                    with self.assertRaisesRegex(RuntimeError, "inert recipe boundary"):
                        port_probe.run("demo", "inert-probe", self.entries, args, prepare,
                                       None, set(), steps=steps, **options)
                prepare.assert_called_once_with(self.entries, self.directory, self.packages, None)
                steps.assert_called_once_with(self.queries, [self.directory / "mods" / "native-support.mmc"])
                recipe.assert_called_once_with("demo", reports, 1, {"native-support": "inert-staged"},
                                               steps=["cmd say inert"], **options)

    def test_terminal_assertion_matches_native_storage_not_network_or_old_spellings(self):
        recipe = port_probe.scenario("demo", [{"package": "native-demo"}], 1, reject_native_stop_errors=True)
        directive = recipe.splitlines()[-1]
        self.assertEqual(directive, NATIVE_STORAGE_REJECT)
        verb, pattern = directive.split(" ", 1)
        waiting, _, command, _, compiled = fast_scenario.parse_assertion(verb, pattern)
        self.assertFalse(waiting)
        self.assertIsNone(command)
        self.assertEqual(len(compiled), 1)
        for line in (
            "Failed to save dimension during shutdown: error",
            "Failed to save maps during shutdown: error",
            "Failed to join map save task during shutdown: error",
            "Failed to save level.dat: error",
            "Failed flushing chunk data: error",
            "Failed flushing entity data: error",
            "Failed flushing due regions: error",
            "Failed syncing idle regions: error",
            "Failed writing Chunk to disk error",
            "Failed writing region file: error",
        ):
            with self.subTest(line=line):
                self.assertIsNotNone(compiled[0].search("[ERROR] " + line))
        for line in (
            "Failed to flush packets for client 1: error",
            "Failed to flush socket: error",
            "Failed to write chunk data id: error",
            "Failed to write chunk data: error",
            "Failed to write region: error",
            "failed writing region file: error",
            "Flushing chunk and entity data to disk",
            "Saved the game",
            "[scenario] normal-stop exit-code=0",
        ):
            with self.subTest(line=line):
                self.assertIsNone(compiled[0].search(line))

    def test_standalone_command_builder_keeps_existing_caller_behavior(self):
        steps = port_worldgen.commands(self.queries, [Path("inert-support.mmc")])
        self.assertEqual(steps[steps.index("start") + 1],
                         r"await 30 moddedmc: registered command /port_check_worldgen\s")


if __name__ == "__main__":
    unittest.main()
