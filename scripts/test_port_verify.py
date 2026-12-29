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
import pack_mod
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

    def test_queued_preflight_runs_before_cargo_and_preserves_the_first_failure(self):
        import port_queue
        out = io.StringIO()
        with patch.object(port_queue, "submit_job", return_value={}) as submit, redirect_stdout(out):
            port_queue.main(["submit", "--root", str(self.root), "--verify", "--crates", "demo", "--fast",
                             "--preflight", "demo", "--native", "mill"])
        cmd = submit.call_args.kwargs["cmd"]
        self.assertEqual(cmd[3:5], ["verify", "--crates"])
        counts = dict(selected=1, issues=1, standalone=0, needs_kit=0, unchecked_stock_syntax=0)
        failure = {"name": "mill", "issue": "missing fixture"}
        def run(argv, **kwargs):
            if "checks" in argv:
                return subprocess.CompletedProcess(argv, 0, stdout=json.dumps(counts), stderr="")
            return _ok_proc(argv)
        counts["first_issue"] = failure
        with patch.object(mmc_port.subprocess, "run", side_effect=run) as child:
            code, text, _ = self.run_cli(*cmd[3:])
            self.assertEqual(code, 1)
            self.assertEqual(child.call_count, 1)
            self.assertEqual(child.call_args.args[0][3:], ["checks", "demo", "--native", "mill"])
            self.assertEqual(json.loads(text)["stages"][0]["first_issue"], failure)
            counts.pop("first_issue")
            counts["issues"] = 0
            code, text, _ = self.run_cli(*cmd[3:])
            self.assertEqual(code, 0)
            self.assertEqual([s["stage"] for s in json.loads(text)["stages"]],
                             ["checks", "fmt-check", "check", "test", "pack"])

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

    def test_fmt_failure_preserves_legacy_tail_and_complete_exact_raw_streams(self):
        stdout = ("Diff in /selected/source.rs:10:\r\n" + "".join(
            f"  line {i} – exact rustfmt context with spaces\r\n" for i in range(100))).encode("utf-8")
        stderr = b"\x1b[31mformatter details\x1b[0m\r\n"

        def fail(cmd, **kwargs):
            self.assertFalse(kwargs["text"])
            return subprocess.CompletedProcess(cmd, 1, stdout=stdout, stderr=stderr)

        with patch.object(mmc_port.subprocess, "run", side_effect=fail) as child:
            code, out, _ = self.run_cli("verify", "-c", "demo", "--strict")
        self.assertEqual(code, 1)
        self.assertEqual(child.call_count, 1)
        result = json.loads(out)
        self.assertEqual(result["failed_stage"], "fmt-check")
        stage = result["stages"][0]
        self.assertEqual(stage["cmd"], ["cargo", "fmt", "-p", "demo", "--", "--check"])
        self.assertFalse(stage["ok"])
        self.assertEqual(stage["exit_code"], 1)
        self.assertEqual(stage["stdout_tail"], mmc_port._tail_text(stdout.decode("utf-8")))
        self.assertEqual(stage["stderr_tail"], mmc_port._tail_text(stderr.decode("utf-8")))
        self.assertFalse(stage["stdout_tail"].startswith("Diff in"))
        self.assertLessEqual(len(stage["stdout_tail"].splitlines()), 40)
        receipt = stage["fmt_report"]
        self.assertTrue(receipt["complete"])
        self.assertFalse(receipt["truncated"])
        self.assertEqual(receipt["encoding"], "utf-8")
        for name, raw in (("stdout", stdout), ("stderr", stderr)):
            self.assertEqual(receipt[name]["bytes"], len(raw))
            self.assertEqual(receipt[name]["sha256"], hashlib.sha256(raw).hexdigest())
            self.assertEqual(receipt[name]["text"].encode("utf-8"), raw)

    def test_fmt_failure_never_labels_a_partial_or_non_utf8_report_complete(self):
        cap = mmc_port._FMT_FAILURE_REPORT_MAX_BYTES
        for stdout, stderr, complete, truncated, reason in (
                (b"a" * (cap - 1), b"b", True, False, None),
                (b"a" * cap, b"b", False, True, "byte_limit"),
                (b"a", b"\xff", False, False, "not_utf8"),
                (b"a", "text without raw capture", False, None, "raw_capture_unavailable")):
            with self.subTest(complete=complete, truncated=truncated, reason=reason):
                proc = subprocess.CompletedProcess([], 1, stdout=stdout, stderr=stderr)
                with patch.object(mmc_port.subprocess, "run", return_value=proc):
                    code, text, _ = self.run_cli("verify", "-c", "demo", "--fmt-check")
                self.assertEqual(code, 1)
                stage = json.loads(text)["stages"][0]
                self.assertIn("stdout_tail", stage)
                full = stage["fmt_report"]
                self.assertEqual(full["byte_limit"], cap)
                self.assertEqual(full["complete"], complete)
                self.assertEqual(full["truncated"], truncated)
                self.assertEqual(full.get("reason"), reason)
                for name, raw in (("stdout", stdout), ("stderr", stderr)):
                    self.assertEqual(full[name]["bytes"], len(raw) if isinstance(raw, bytes) else None)
                    self.assertEqual(full[name]["sha256"],
                                     hashlib.sha256(raw).hexdigest() if isinstance(raw, bytes) else None)
                    if complete:
                        self.assertEqual(full[name]["text"].encode("utf-8"), raw)
                    else:
                        self.assertNotIn("text", full[name])

    def test_complete_fmt_report_is_failure_only_and_other_stage_shape_is_unchanged(self):
        with patch.object(mmc_port.subprocess, "run",
                          return_value=subprocess.CompletedProcess([], 0, stdout=b"", stderr=b"")) as child:
            code, out, _ = self.run_cli("verify", "-c", "demo", "--fmt-check")
        self.assertEqual(code, 0)
        self.assertFalse(child.call_args.kwargs["text"])
        self.assertNotIn("fmt_report", json.loads(out)["stages"][0])
        with patch.object(mmc_port.subprocess, "run",
                          return_value=subprocess.CompletedProcess([], 101, stdout="", stderr="actual check red")) as child:
            code, out, _ = self.run_cli("verify", "-c", "demo", "--check")
        self.assertEqual(code, 1)
        self.assertTrue(child.call_args.kwargs["text"])
        stage = json.loads(out)["stages"][0]
        self.assertEqual(stage["stderr_tail"], "actual check red")
        self.assertNotIn("fmt_report", stage)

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

    def paired_fixture(self):
        def git(*args):
            return subprocess.check_output(["git", "-C", str(self.root), *args]).decode().strip()

        files = {
            ".gitignore": "cache/\ntarget/\n*.ignored\n",
            ".cargo/config.toml": "[build]\n",
            "Cargo.toml": '[workspace]\nmembers=["mods/demo", "api"]\n',
            "Cargo.lock": "version = 4\n",
            "rust-toolchain.toml": '[toolchain]\nchannel="1.100.0"\n',
            "api/Cargo.toml": '[package]\nname="moddedmc-api"\nversion="0.1.0"\n',
            "api/src/abi.rs": "pub const ABI_VERSION: u32 = 1;\n",
            "mods/demo/Cargo.toml": '[package]\nname="demo"\nversion="0.1.0"\n',
            "mods/demo/src/lib.rs": "pub fn demo() {}\n",
            "mods/demo/resources/data/demo/recipe/test.json": "{}\n",
            "scripts/pack_mod.py": "# exact selected control in the inert source fixture\n",
            "scripts/mod-dependencies.json": "{}\n",
            "tests/scenarios/paired-paid.txt": "boot fresh demo.mmc\nstop\n",
            "tests/client/paired-paid.txt": "# packages: demo.mmc\nstart\nclient join\nstop\n",
        }
        for name, body in files.items():
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(body.encode())
        git("init", "-b", "main")
        git("config", "user.name", "Paired fixture")
        git("config", "user.email", "paired@example.invalid")
        git("config", "core.autocrlf", "false")
        git("add", ".")
        owner = "a" * 40
        git("update-index", "--add", "--cacheinfo", "160000," + owner + ",engine/pumpkin")
        git("commit", "-m", "selected source without nested owner")
        revision, tree = git("rev-parse", "HEAD"), git("rev-parse", "HEAD^{tree}")
        (self.root / "cache").mkdir()
        harness = self.root / "cache" / "moddedmc-harness"
        harness.write_bytes(b"explicit trusted fixture harness")
        harness.chmod(0o700)
        kit = self.root / "cache" / "paired-kit"
        args = ["verify", "-c", "demo", "--strict", "--pack", "--profile", "pack",
                "--paired-kit-output", str(kit), "--paired-source-revision", revision,
                "--paired-source-tree", tree, "--paired-engine-gitlink", owner,
                "--paired-harness-sha256", hashlib.sha256(harness.read_bytes()).hexdigest(),
                "--preflight", "demo", "--native", "paired-paid", "--stock", "paired-paid", "--harness", str(harness)]
        return git, kit, args, (revision, tree, owner)

    def test_paired_precheck_rejects_before_any_cargo_or_output(self):
        _, kit, args, _ = self.paired_fixture()
        counts = dict(selected=2, issues=1, standalone=0, needs_kit=0, unchecked_stock_syntax=0,
                      first_issue=dict(lane="stock", name="paired-paid", issue="line 296: step after stop"))
        real_run = subprocess.run
        calls = []

        def fake_run(cmd, **kwargs):
            if "checks" in cmd and str(self.root / "scripts/mmc_port.py") in cmd:
                calls.append(cmd)
                return subprocess.CompletedProcess(cmd, 1, stdout=json.dumps(counts), stderr="")
            if cmd[0] == "cargo":
                self.fail("Cargo dispatched before paired fixture syntax passed")
            return real_run(cmd, **kwargs)

        with patch.object(mmc_port.subprocess, "run", side_effect=fake_run):
            code, text, _ = self.run_cli(*args)
        report = json.loads(text)
        self.assertEqual(code, 1)
        self.assertEqual(report["failed_stage"], "checks")
        self.assertEqual(report["stages"][0]["first_issue"], counts["first_issue"])
        self.assertEqual(len(calls), 1)
        self.assertNotIn("--mods-directory", calls[0])
        self.assertIsNone(report["postbuild_kit"])
        self.assertEqual(set(report["paired_checks"]["fixtures"]),
                         {"tests/scenarios/paired-paid.txt", "tests/client/paired-paid.txt"})
        self.assertFalse(kit.exists())

        # Incomplete selection and a changed harness fail without any Cargo.
        counts.update(selected=1, issues=0)
        with patch.object(mmc_port.subprocess, "run", side_effect=fake_run):
            code, text, _ = self.run_cli(*args)
        self.assertEqual(code, 1)
        self.assertIn("selection_mismatch", json.loads(text)["stages"][0]["blockers"])
        bad = args.copy()
        bad[bad.index("--paired-harness-sha256") + 1] = "0" * 64
        with patch.object(mmc_port, "_run_verify_stage") as child, self.assertRaises(SystemExit):
            self.run_cli(*bad)
        child.assert_not_called()
        self.assertFalse(kit.exists())

    def test_paired_actual_pack_custody_exists_before_red_postpack_checks(self):
        _, kit, args, pins = self.paired_fixture()
        calls = []
        counts = dict(selected=2, issues=0, standalone=0, needs_kit=0, unchecked_stock_syntax=0)
        native_bytes = b"inert compiled library for package custody unit test"
        target = self.root / "target"
        _, member, pattern = pack_mod.host_lib_spec()
        lib = target / "pack" / pattern.format(stem="demo")
        real_run = subprocess.run

        def fake_cargo(cmd, **kwargs):
            if cmd[:2] == ["cargo", "build"]:
                lib.parent.mkdir(parents=True, exist_ok=True)
                lib.write_bytes(native_bytes)
                return _ok_proc(cmd)
            return real_run(cmd, **kwargs)

        def child(cmd, **kwargs):
            calls.append(cmd)
            if "checks" in cmd:
                if "--mods-directory" in cmd:
                    # Only the simulated later kit-dependent check fails;
                    # actual pack bytes and final manifest already exist.
                    self.assertEqual(Path(cmd[cmd.index("--mods-directory") + 1]), kit / "mods")
                    raw = json.loads((kit / "postbuild.json").read_bytes())
                    package = kit / "mods/demo.mmc"
                    self.assertEqual(raw["packages"]["demo.mmc"], hashlib.sha256(package.read_bytes()).hexdigest())
                    failed = dict(counts, issues=1, first_issue=dict(lane="stock", issue="kit differs"))
                    return subprocess.CompletedProcess(cmd, 1, stdout=json.dumps(failed), stderr="")
                self.assertFalse(kit.exists())
                return subprocess.CompletedProcess(cmd, 0, stdout=json.dumps(counts), stderr="")
            if cmd[0] == "cargo":
                return _ok_proc(cmd)
            if str(self.root / "scripts/pack_mod.py") in cmd:
                # Simulate the Rust compiler only; execute the actual
                # ordinary packer, exclusive ZIP and manifest publication.
                with patch.object(pack_mod, "ROOT", self.root), \
                        patch.object(pack_mod.subprocess, "run", side_effect=fake_cargo), \
                        patch.object(pack_mod, "resolve_target_dir", return_value=target), \
                        patch.object(pack_mod, "guard_shared_sdk_cache", return_value=None), \
                        redirect_stdout(io.StringIO()):
                    self.assertEqual(pack_mod.main(cmd[3:]), 0)
                return _ok_proc(cmd)
            return real_run(cmd, **kwargs)

        with patch.object(mmc_port.subprocess, "run", side_effect=child):
            code, text, _ = self.run_cli(*args)
        report = json.loads(text)
        self.assertEqual(code, 1)
        self.assertEqual(report["failed_stage"], "checks-after-pack")
        self.assertEqual([row["stage"] for row in report["stages"]],
                         ["checks", "fmt-check", "check", "clippy", "test", "pack", "checks-after-pack"])
        manifest = (kit / "postbuild.json").read_bytes()
        custody = report["postbuild_kit"]
        self.assertEqual(custody["manifest_sha256"], hashlib.sha256(manifest).hexdigest())
        self.assertTrue(custody["postbuild_only"] and custody["package_bytes_verified"])
        self.assertFalse(custody["runtime_ready"] or custody["prebuild_cache_hit"])
        self.assertTrue(custody["source"]["engine_gitlink_only"])
        self.assertFalse(custody["source"]["nested_engine_verified"])
        self.assertEqual((custody["native_gameplay"], custody["stock_gameplay"]), ("not_run", "not_run"))
        self.assertEqual(custody["artifacts"][0]["native_member"], member)
        self.assertEqual(custody["artifacts"][0]["native_sha256"], hashlib.sha256(native_bytes).hexdigest())
        source = pack_mod.postbuild_source_identity(self.root, ["demo"], *pins)
        self.assertEqual(pack_mod.verify_postbuild_kit(self.root, kit, ["demo"], "pack", source), custody)
        with self.assertRaises(ValueError):
            pack_mod.postbuild_destination(self.root, kit)
        package = kit / "mods/demo.mmc"
        original = package.read_bytes()
        with patch.object(pack_mod, "resolve_target_dir", return_value=target), self.assertRaises(FileExistsError):
            pack_mod.pack_crate(crate="demo", root=self.root, out_dir=kit / "mods",
                                profile="pack", no_build=True, exclusive_output=True)
        self.assertEqual(package.read_bytes(), original)
        package.write_bytes(original + b"changed")
        with self.assertRaises(ValueError):
            pack_mod.verify_postbuild_kit(self.root, kit, ["demo"], "pack", source)
        package.write_bytes(original)
        (kit / "postbuild.json").write_bytes(manifest + b"changed")
        with self.assertRaises(ValueError):
            pack_mod.verify_postbuild_kit(self.root, kit, ["demo"], "pack", source)
        (kit / "postbuild.json").unlink()
        with self.assertRaises(ValueError):
            pack_mod.verify_postbuild_kit(self.root, kit, ["demo"], "pack", source)

    def test_postbuild_source_pin_and_selected_visibility_fail_closed_without_nested_checkout(self):
        git, _, _, pins = self.paired_fixture()
        proof = pack_mod.postbuild_source_identity(self.root, ["demo"], *pins)
        self.assertEqual((proof["revision"], proof["tree"], proof["engine_gitlink"]), pins)
        self.assertFalse(proof["nested_engine_verified"])
        self.assertFalse((self.root / "engine/pumpkin/.git").exists())
        with self.assertRaises(ValueError):
            pack_mod.postbuild_source_identity(self.root, ["demo"], pins[0], "b" * 40, pins[2])
        git("update-index", "--skip-worktree", "mods/demo/src/lib.rs")
        with self.assertRaisesRegex(ValueError, "hidden"):
            pack_mod.postbuild_source_identity(self.root, ["demo"], *pins)
        git("update-index", "--no-skip-worktree", "mods/demo/src/lib.rs")
        ignored = self.root / "mods/demo/resources/data/demo/extra.ignored"
        ignored.write_bytes(b"not a reviewed resource")
        with self.assertRaisesRegex(ValueError, "ignored"):
            pack_mod.postbuild_source_identity(self.root, ["demo"], *pins)
        ignored.unlink()
        manifest = self.root / "mods/demo/Cargo.toml"
        original = manifest.read_bytes()
        manifest.write_bytes(original + b"# changed\n")
        with self.assertRaisesRegex(ValueError, "dirty"):
            pack_mod.postbuild_source_identity(self.root, ["demo"], *pins)
        manifest.write_bytes(original)
        git("update-index", "--cacheinfo", "160000," + "b" * 40 + ",engine/pumpkin")
        with self.assertRaisesRegex(ValueError, "gitlink"):
            pack_mod.postbuild_source_identity(self.root, ["demo"], *pins)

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
