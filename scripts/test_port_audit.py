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

    def test_historical_window_ignores_later_schema_and_keeps_crossing_commands(self):
        path = self.root / "history.jsonl"
        rows = [dict(at=2, event="start", mode="checks"), dict(at=7, event="end", exit=0),
                dict(at=8, event="start", mode="future-command"), dict(at=9, event="end", exit=1)]
        path.write_text("".join(json.dumps(dict(v=1, id="a" * 32, **row)) + "\n" for row in rows))
        report = audit.summarize([path], 5, 8)
        self.assertEqual((report["completed"], report["recorded_wall_s"], report["invalid_rows"]), (1, 2, 0))
        self.assertEqual(audit.summarize([path], 5, 10)["invalid_rows"], 1)

    def test_stock_input_refusal_records_counts_without_paths(self):
        import mmc_port
        with (patch.object(sys, "argv", ["mmc_port.py", "stock-inputs", "--gradle-home",
                                         str(self.root / "private-source")]), redirect_stdout(io.StringIO())):
            self.assertEqual(audit.run(mmc_port.main, "stock-inputs"), 1)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["rejections"], {"stock-inputs": 1})
        self.assertEqual(report["counts"]["stock-inputs"]["missing"], 2)
        self.assertNotIn("private-source", "".join(path.read_text() for path in self.files()))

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

    def test_locked_settings_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-json-settings"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-json-settings", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-json-settings-preview": 3, "render-locked-json-settings": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-json-settings-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_item_fuel_defaults_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-item-fuel-defaults"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-item-fuel-defaults", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-item-fuel-defaults-preview": 3, "render-locked-native-item-fuel-defaults": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-item-fuel-defaults-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_machine_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-machine-results"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-machine-results", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-machine-results-preview": 3, "render-locked-machine-results": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-machine-results-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_machine_envelopes_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-machine-envelopes"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-machine-envelopes", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-machine-envelopes-preview": 3, "render-locked-native-machine-envelopes": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-machine-envelopes-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_screen_slots_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-screen-slots"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-screen-slots", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-screen-slots-preview": 3, "render-locked-native-screen-slots": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-screen-slots-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_pose_rows_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-pose-rows"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-pose-rows", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-pose-rows-preview": 3, "render-locked-native-pose-rows": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-pose-rows-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_saved_banks_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-saved-banks"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-saved-banks", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-saved-banks-preview": 3, "render-locked-saved-banks": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-saved-banks-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_boolean_variants_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-boolean-variants"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-boolean-variants", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-boolean-variants-preview": 3, "render-locked-boolean-variants": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-boolean-variants-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_stack_limits_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-stack-limits"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-stack-limits", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-stack-limits-preview": 3, "render-locked-native-stack-limits": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-stack-limits-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_machine_owner_unions_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-machine-owner-unions"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-machine-owner-unions", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-machine-owner-unions-preview": 3,
            "render-locked-native-machine-owner-unions": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-machine-owner-unions-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_locked_native_armor_components_render_is_distinct_from_fresh_archive_modules(self):
        with patch.object(sys, "argv", ["batch", "--render-locked-native-armor-components"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], False), "batch"), 1)
            self.assertEqual(audit.run(lambda: 1, "batch"), 1)
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": []}], False), "batch"), 0)
        with patch.object(sys, "argv", ["batch", "--render-locked-native-armor-components", "--write"]):
            self.assertEqual(audit.run(lambda: audit.module_exit([{"changes": ["private.rs"]}], True), "batch"), 0)
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["modes"], {
            "render-locked-native-armor-components-preview": 3,
            "render-locked-native-armor-components": 1,
        })
        self.assertEqual(report["nonzero_modes"], {"render-locked-native-armor-components-preview": 2})
        self.assertEqual((report["previews_with_changes"], report["other_nonzero"]), (1, 1))
        self.assertNotIn("private.rs", "".join(p.read_text() for p in self.files()))

    def test_connection_failure_precedes_fixture_type_and_ignores_history(self):
        first = dict(previous="client wait_chunks", step="client entity_bounds", reason="No unique tracked cod")
        self.assertEqual(audit.failure_group(first, "failed"), "entity")
        first.update(reason="client launcher exited before readiness: exit status: 1")
        self.assertEqual(audit.failure_group(first, "failed"), "readiness")
        first.update(reason="client readiness deadline exceeded")
        self.assertEqual(audit.failure_group(first, "failed"), "readiness")
        first.update(launcher_signal="MissingEGL")
        self.assertEqual(audit.failure_group(first, "failed"), "stock-graphics")
        self.assertEqual(audit.failure_group("MissingEGL", "failed"), "stock-graphics")
        self.assertIn("do not widen", audit.HINTS["stock-graphics"])
        first.update(launcher_signal="MissingFlite")
        self.assertEqual(audit.failure_group(first, "failed"), "stock-narrator")
        self.assertEqual(audit.failure_group("MissingFlite", "failed"), "stock-narrator")
        self.assertIn("keep the strict render assertion", audit.HINTS["stock-narrator"])
        first.pop("launcher_signal")
        first.update(reason="client reply deadline exceeded")
        self.assertEqual(audit.failure_group(first, "failed"), "reply-timeout")
        first.update(reason="client disconnected before replying")
        self.assertEqual(audit.failure_group(first, "failed"), "disconnect")
        first.update(launcher_signal="NoSuchMethodError")
        self.assertEqual(audit.failure_group(first, "failed"), "linkage")
        first.update(launcher_signal="OutOfMemoryError")
        self.assertEqual(audit.failure_group(first, "failed"), "client-memory")

    def test_registration_reason_precedes_generic_boot_failure_without_guessing_from_step(self):
        reason = ("moddedmc: alexscaves failed to register (code 2); observed duplicate "
                  "Content.add_block id=alexscaves:geothermal_vent; No package load summary this boot")
        self.assertEqual(audit.failure_group(dict(reason=reason, step="start"), "failed"), "registration")
        self.assertEqual(audit.failure_group(
            "moddedmc: other failed to register (code 2); server did not start", "failed"), "registration")
        self.assertEqual(audit.failure_group(
            dict(reason="FAIL: assertion", step=reason), "failed"), "assertion")
        self.assertIn("code 2 alone", audit.HINTS["registration"])

    def test_unchanged_pack_with_competing_builds_still_needs_selection(self):
        def plan(**counts):
            audit.measure("intake-plan", dict(alternatives=2, **counts))
            return 1
        with patch.object(sys, "argv", ["intake", "--plan"]):
            for row in ({}, {"drift": 2}, {"rejected": 1}, {"failed": 1}, {"reduced": 2}):
                audit.run(lambda: plan(**row), "intake")
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual((report["nonzero"], report["plans_needing_selection"]), (5, 2))
        self.assertEqual((report["plans_with_drift_only"], report["other_nonzero"]), (0, 3))

    def test_pack_and_preflight_counts_require_matching_completed_runs_and_exclude_private_fields(self):
        def measure(mode, code, **report):
            audit.measure(mode, dict(report, query="private", packages=["private.mmc"]))
            return code
        with patch.object(sys, "argv", ["intake", "--plan"]):
            audit.run(lambda: measure("intake-plan", 1, planned=2, drift=3), "intake")
            audit.run(lambda: measure("intake-plan", 1, planned=5, drift=1, failed=2), "intake")
            audit.run(lambda: measure("plan", 1, planned=30, drift=9), "intake")
        with patch.object(sys, "argv", ["assistant", "checks"]):
            audit.run(lambda: measure("checks", 0, selected=4, issues=2), "checks")
            audit.run(lambda: measure("checks", 0, selected=0), "checks")
            audit.run(lambda: measure("checks", 1, selected=1, needs_kit=1), "checks")
            audit.run(lambda: measure("checks", 0, selected=1), "checks")
        with patch.object(audit, "_current", "a" * 32):
            audit.emit("counts", mode="checks", counts=dict(selected=100, private=3))
        report = audit.summarize(self.files(), 0, 10**10)
        self.assertEqual(report["counts"]["intake-plan"]["planned"], 7)
        self.assertEqual(report["counts"]["checks"]["issues"], 2)
        self.assertEqual(report["check_outcomes"], {"false_success": 2, "blocked": 1, "passed": 1})
        self.assertEqual((report["nonzero"], report["plans_with_drift_only"], report["other_nonzero"]), (4, 1, 3))
        self.assertEqual(report["invalid_rows"], 1)
        self.assertNotIn("private", json.dumps(report))
        self.assertNotIn("private.mmc", "".join(p.read_text() for p in self.files()))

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

    def test_repeat_cost_and_evidence_follow_completion_order_across_workers(self):
        other = self.root / "second"

        def fail(root, key, at, elapsed, replies, case="feed"):
            first = dict(case=case, step="expect inventory 2", line=at, reason="FAIL: private", replies=replies)
            state = dict(status="failed", at=at, dispatched=at - elapsed, eligible=0, first=first)
            with (patch.object(audit, "ROOT", root), patch.object(audit, "_current", key * 32),
                  patch.object(audit.time, "time", return_value=at)):
                audit.task(key * 64, key * 40, dict(kind="native", id="native"), state)

        fail(other, "a", 100, 90, ["private slot 1"])
        fail(self.root, "b", 112, 5, ["private slot 2"])
        fail(self.root, "c", 140, 25, ["private slot 1"])
        fail(self.root, "d", 110, 70, ["private slot 3"], "take")
        fail(other, "e", 150, 35, ["private slot 4"], "take")
        with patch.object(audit.time, "time", return_value=155):
            code, out, err = self.cli("--audit", "--root", str(self.root), "--root", str(other))
        self.assertEqual((code, err), (0, ""))
        report = json.loads(out)
        self.assertEqual(report["task_outcomes"], {"native.failed": 5})
        take, feed = report["repeats"]
        self.assertEqual((feed["count"], feed["after_first_run_s"], take["after_first_run_s"]), (3, 30, 35))
        self.assertEqual(feed["comparison"], "same_reason_and_replies")
        self.assertEqual((feed["compare_with"]["line"], feed["latest"]["line"]), (100, 140))
        self.assertEqual((feed["compare_with"]["root"], feed["latest"]["root"]), (2, 1))
        self.assertEqual(take["comparison"], "different_evidence")
        self.assertEqual((take["compare_with"]["root"], take["latest"]["root"]), (1, 2))
        for text in [out, *(p.read_text() for p in self.root.rglob("*.jsonl"))]:
            self.assertNotIn("private", text)
            self.assertNotIn(self.root.name, text)

    def test_legacy_stock_repeats_compare_local_receipts_without_replay(self):
        import importer_cohort as cohort

        # Older events have a step signature but no observation digest.
        task = dict(kind="stock", scenario="potato", id="stock-potato")
        key = json.dumps(["stock", "potato", "expect count", "assertion"])
        signature = hashlib.sha256(key.encode()).hexdigest()[:16]
        for n, prefix in enumerate("ab"):
            plan = dict(version=1, revision=prefix * 40, tasks=[task])
            claim = cohort.digest_obj(plan)
            folder = self.root / "run/importer-cohorts" / claim
            (folder / task["id"]).mkdir(parents=True)
            cohort.nb.put(folder / "plan.json", plan)
            first = dict(step="expect count", line=51 + n, reason="console did not match private")
            state = folder / task["id"] / "state.json"
            cohort.nb.put(state, dict(status="failed", report=dict(first=first)))
            with patch.object(audit, "_current", prefix * 32):
                audit.emit("task", kind="stock", task=task["id"], plan=claim, revision=plan["revision"],
                           status="failed", group="assertion", line=first["line"], signature=signature)

        def repeat():
            code, out, err = self.cli("--audit")
            self.assertEqual((code, err), (0, ""))
            self.assertNotIn("private", out)
            report = json.loads(out)
            self.assertEqual(report["task_outcomes"], {"stock.failed": 2})
            return report["repeats"][0]

        before = {p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        match = repeat()
        self.assertEqual(match["comparison"], "same_reason_no_replies")
        self.assertIn("result.output", match["advice"])
        self.assertEqual(before, {p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()})
        first["reason"] = "console did not match another private message"
        cohort.nb.put(state, dict(status="failed", report=dict(first=first)))
        self.assertEqual(repeat()["comparison"], "different_evidence")
        first["step"] = "expect a different check"
        cohort.nb.put(state, dict(status="failed", report=dict(first=first)))
        self.assertEqual(repeat()["comparison"], "unavailable")
        state.write_text("{")
        self.assertEqual(repeat()["comparison"], "unavailable")
        state.unlink()
        self.assertEqual(repeat()["comparison"], "unavailable")

    def test_stock_pin_drift_is_distinct_from_gameplay_and_other_kit_failures(self):
        for reason in ("input hash mismatch: /private/moddedmc-companion-0.1.0.jar",
                       "Companion pin changed before client launch", "stock case selected a different Companion"):
            self.assertEqual(audit.failure_group(reason, "failed"), "companion")
        self.assertEqual(audit.failure_group("input hash mismatch: /private/demo.mmc", "failed"), "inputs")
        self.assertEqual(audit.failure_group("FAIL: expect inventory 4", "failed"), "inventory")

    def test_dispatch_records_blocked_tasks_and_protects_original_claim(self):
        # The setup already owns and binds self.root; keep that fixture under the cleaned Git environment.
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(lambda _root: self._exercise_dispatch_records_blocked_tasks_and_protects_original_claim())

    def _exercise_dispatch_records_blocked_tasks_and_protects_original_claim(self):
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
