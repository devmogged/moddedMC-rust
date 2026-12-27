"""Unit tests for mmc_port.py verify fast-loop and importer_cohort status hints."""

from contextlib import redirect_stderr, redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import importer_cohort
import mmc_port
import port_context


def _ok_proc(cmd, **_kwargs):
    return subprocess.CompletedProcess(cmd, 0, stdout="ok\n", stderr="")


class VerifyFastLoopTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.enterContext(patch.object(port_context, "ROOT", self.root))

    def run_cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = mmc_port.main(list(args))
        return code, out.getvalue(), err.getvalue()

    def test_fast_preset_batches_crates_in_order(self):
        calls = []

        def fake_run(cmd, **kwargs):
            calls.append(cmd)
            return _ok_proc(cmd)

        with patch.object(mmc_port.subprocess, "run", side_effect=fake_run):
            code, out, _ = self.run_cli("verify", "-c", "mod_a,mod_b", "-c", "mod_b,mod_c", "--fast")

        self.assertEqual(code, 0)
        report = json.loads(out)
        self.assertTrue(report["ok"])
        self.assertEqual(report["crates"], ["mod_a", "mod_b", "mod_c"])
        self.assertEqual([s["stage"] for s in report["stages"]], ["fmt", "check", "test", "pack"])
        self.assertEqual(calls[0], ["cargo", "fmt", "-p", "mod_a", "-p", "mod_b", "-p", "mod_c"])
        self.assertEqual(calls[1], ["cargo", "check", "--tests", "-p", "mod_a", "-p", "mod_b", "-p", "mod_c"])
        self.assertEqual(calls[2], ["cargo", "test", "-p", "mod_a", "-p", "mod_b", "-p", "mod_c"])
        self.assertIn("-c", calls[3])
        self.assertIn("mod_a,mod_b,mod_c", calls[3])
        self.assertIn("dev-pack", calls[3])

    def test_strict_preset_fails_fast_before_clippy_and_test(self):
        calls = []

        def fake_run(cmd, **kwargs):
            calls.append(cmd)
            if cmd[:2] == ["cargo", "check"]:
                return subprocess.CompletedProcess(cmd, 101, stdout="", stderr="error[E0425]: missing symbol\n")
            return _ok_proc(cmd)

        with patch.object(mmc_port.subprocess, "run", side_effect=fake_run):
            code, out, _ = self.run_cli("verify", "--crates", "mod_a", "--strict")

        self.assertEqual(code, 1)
        report = json.loads(out)
        self.assertFalse(report["ok"])
        self.assertEqual(report["failed_stage"], "check")
        self.assertEqual([s["stage"] for s in report["stages"]], ["fmt-check", "check"])
        self.assertEqual(len(calls), 2)
        self.assertIn("E0425", report["stages"][1]["stderr_tail"])

    def test_native_stage_computes_sha256_and_runs_diagnose_on_failure(self):
        plan = self.root / "plan.json"
        plan.write_text(json.dumps({"tasks": []}), encoding="utf-8")
        expected_sha = hashlib.sha256(plan.read_bytes()).hexdigest()
        calls = []

        def fake_run(cmd, **kwargs):
            calls.append(cmd)
            return subprocess.CompletedProcess(cmd, 1, stdout="", stderr="cohort failed\n")

        with (
            patch.object(mmc_port.subprocess, "run", side_effect=fake_run),
            patch.object(mmc_port, "diagnose", return_value={"status": "failed", "first": "slot mismatch"}) as diag,
        ):
            code, out, _ = self.run_cli("verify", "--native", str(plan))

        self.assertEqual(code, 1)
        report = json.loads(out)
        self.assertEqual(report["failed_stage"], "native")
        self.assertIn(expected_sha, calls[0])
        with patch.object(importer_cohort, "dispatch", return_value=0) as dispatch:
            self.assertEqual(importer_cohort.main(calls[0][4:]), 0)
            dispatch.assert_called_once()
        self.assertEqual(report["stages"][0]["diagnosis"]["first"], "slot mismatch")
        diag.assert_called_once()

    def test_conflicting_fmt_flags_rejected(self):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            with self.assertRaises(SystemExit) as res:
                mmc_port.main(["verify", "-c", "mod_a", "--fmt", "--fmt-check"])
        self.assertEqual(res.exception.code, 1)
        self.assertIn("not both", err.getvalue())

    def test_cohort_status_hint_lists_latest_existing_claim(self):
        cohorts = self.root / "run/importer-cohorts"
        old_claim = cohorts / ("a" * 64)
        old_claim.mkdir(parents=True)
        plan = {"schema": 1, "tasks": []}
        with patch.object(importer_cohort, "precheck", return_value=({}, {})):
            with self.assertRaises(ValueError) as ctx:
                importer_cohort.status(plan, self.root)
        msg = str(ctx.exception)
        self.assertIn("no claim for this exact plan", msg)
        self.assertIn("aaaaaaaaaaaa", msg)


if __name__ == "__main__":
    unittest.main()
