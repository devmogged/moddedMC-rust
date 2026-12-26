import hashlib
import io
import json
import runpy
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_audit as audit


class AuditTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.enterContext(patch.object(audit, "ROOT", self.root))

    def cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with patch.object(sys, "argv", ["port_batch.py", *args]), redirect_stdout(out), redirect_stderr(err):
            with self.assertRaises(SystemExit) as result:
                runpy.run_module("port_batch", run_name="__main__")
        return result.exception.code, out.getvalue(), err.getvalue()

    def files(self):
        return list(self.root.glob("run/importer-audit/*.jsonl"))

    def test_cli_preserves_failure_and_excludes_inspection(self):
        missing = str(self.root / "sensitive-name")
        code, out, err = self.cli("--run-cohort", missing, "--sha256", "private-digest")
        self.assertEqual((code, out), (1, ""))
        self.assertIn("sensitive-name", err)
        self.assertEqual(self.cli("--prepare-native")[0], 2)
        self.cli("--run-cohort", missing, "--sha256", "private-digest", "--status")
        before = [p.read_bytes() for p in self.files()]
        code, out, err = self.cli("--audit", "--root", str(self.root), "--hours", "1")
        self.assertEqual((code, err), (0, ""))
        report = json.loads(out)
        self.assertEqual(report["nonzero_modes"], {"run-cohort": 1, "prepare-native": 1})
        self.assertEqual(report["rejections"], {"artifact": 1})
        self.assertEqual([p.read_bytes() for p in self.files()], before)
        self.assertNotIn(b"sensitive-name", b"".join(before))
        self.assertNotIn(b"private-digest", b"".join(before))

    def test_only_completed_previews_can_explain_a_nonzero_exit(self):
        with patch.object(sys, "argv", ["batch", "--modules"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual((report["nonzero"], report["previews_with_changes"], report["other_nonzero"]), (2, 1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_connection_failure_precedes_fixture_type_and_ignores_history(self):
        first = dict(previous="client wait_chunks", step="client entity_bounds", reason="No unique tracked cod")
        self.assertEqual(audit.failure_group(first, "failed"), "entity")
        first.update(reason="client reply deadline exceeded")
        self.assertEqual(audit.failure_group(first, "failed"), "reply-timeout")
        first.update(reason="client disconnected before replying")
        self.assertEqual(audit.failure_group(first, "failed"), "disconnect")
        first.update(launcher_signal="NoSuchMethodError")
        self.assertEqual(audit.failure_group(first, "failed"), "linkage")
        first.update(launcher_signal="OutOfMemoryError")
        self.assertEqual(audit.failure_group(first, "failed"), "client-memory")

    def test_repeated_case_across_cohorts_excludes_observations(self):
        for prefix in "ab":
            def run():
                state = dict(status="failed", at=14, dispatched=11, eligible=10,
                             first=dict(case="feed", step="expect inventory 2", line=7, reason="private " + prefix))
                audit.task(prefix * 64, prefix * 40, dict(kind="native", id="native"), state)
                return 1
            with patch.object(sys, "argv", ["batch", "--prepare-native", "--run"]):
                self.assertEqual(audit.run(run, "batch"), 1)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {"prepare-native-run": 2})
        self.assertEqual(report["repeats"][0]["count"], 2)
        self.assertEqual(report["repeats"][0]["latest"]["line"], 7)
        self.assertEqual(report["task_queue_s"], 2)
        self.assertEqual(report["group_run_s"], {"inventory": 6})
        self.assertNotIn("private", "".join(p.read_text() for p in self.files()))

    def test_stock_pin_drift_is_distinct_from_gameplay_and_other_kit_failures(self):
        for reason in ("input hash mismatch: /private/moddedmc-companion-0.1.0.jar",
                       "Companion pin changed before client launch", "stock case selected a different Companion"):
            self.assertEqual(audit.failure_group(reason, "failed"), "companion")
        self.assertEqual(audit.failure_group("input hash mismatch: /private/demo.mmc", "failed"), "inputs")
        self.assertEqual(audit.failure_group("FAIL: expect inventory 4", "failed"), "inventory")

    def test_dispatch_records_blocked_tasks_and_protects_original_claim(self):
        import native_batch

        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        subprocess.run(["git", "-C", str(self.root), "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                        "commit", "-qm", "fixture", "--allow-empty"], check=True)
        plan = dict(version=1, revision="c" * 40,
                    tasks=[dict(kind="check", id="missing", package="counter", after=[])])
        path = self.root / "plan.json"
        path.write_text(json.dumps(plan))
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        with patch.object(native_batch, "ROOT", self.root):
            for _ in range(2):
                self.assertEqual(self.cli("--run-cohort", str(path), "--sha256", digest)[0], 1)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["task_outcomes"], {"check.blocked": 1})
        self.assertEqual(report["first_failure_groups"], {"checkout": 1})
        self.assertEqual(report["rejections"], {"claimed": 1})
        self.assertFalse(report["repeats"])

    def test_midnight_overlap_incomplete_and_torn_rows(self):
        with patch.object(audit, "_current", "a" * 32), patch.object(audit.time, "time", side_effect=[86390, 86410]):
            audit.emit("start", mode="batch")
            audit.emit("end", exit=0)
        self.assertEqual(len(self.files()), 2)
        with self.files()[0].open("ab") as stream:
            def add(key, at, event, **fields):
                row = dict(v=1, id=key * 32, event=event, at=at, **fields)
                stream.write((json.dumps(row) + "\n").encode())
            add("b", 86400, "start", mode="modules-preview")
            add("b", 86420, "end", exit=1)
            add("c", 86401, "start", mode="suite")
            add("d", 86405, "end", exit=1)
            add("e", 86406, "start", mode="/private/path")
            stream.write(b"junk\n" + b"x" * 10000 + b"\n{")
        report = audit.summarize(self.files(), 86395, 86430)
        self.assertEqual(report["recorded_wall_s"], 25)
        self.assertEqual(report["nonzero_modes"], {"modules-preview": 1})
        self.assertEqual((report["completed"], report["unconfirmed"], report["unmatched_ends"]), (2, 1, 1))
        self.assertEqual(report["invalid_rows"], 4)
        self.assertNotIn("private", json.dumps(report))

    def test_unavailable_log_preserves_exit_and_stdout(self):
        (self.root / "run").write_text("occupied")
        out, err = io.StringIO(), io.StringIO()
        with patch.object(sys, "argv", ["suite"]), redirect_stdout(out), redirect_stderr(err):
            self.assertEqual(audit.run(lambda: print("ok"), "suite"), None)
        self.assertEqual(out.getvalue(), "ok\n")
        self.assertIn("audit unavailable", err.getvalue())
        self.assertIsNone(audit._current)


if __name__ == "__main__":
    unittest.main()
