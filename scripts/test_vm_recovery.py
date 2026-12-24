"""Exercise actual cache/manifest restart boundaries without networking or builds."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import sys
import unittest
from unittest.mock import patch
import zipfile

SCRIPT = Path(__file__).with_name("vm-recovery.py")
SPEC = importlib.util.spec_from_file_location("vm_recovery", SCRIPT)
vm = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(vm)


def example():
    return {"format": 1, "source": {"app": "a"*40, "engine": "b"*40}, "stock": False,
            "originals": [{"version": "release1", "filename": "sample.jar", "sha256": "c"*64}],
            "packages": [{"crate": "sample", "asset": {"kind": "original", "version": "release1"}}],
            "tasks": [{"id": "paid", "kind": "native", "scenario": "tests/scenarios/sample.txt",
                       "packages": ["sample"]}]}


class RecoveryTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.cache = Path(self.temp.name)
        self.plan_path = self.cache / "plan.json"

    def plan(self, data):
        vm.atomic_json(self.plan_path, data)
        return vm.read_plan(self.plan_path)

    def test_exact_plan_and_no_arbitrary_command_or_path(self):
        row = example()
        self.assertEqual(self.plan(row), row)
        for bad in [
                row | {"command": "run arbitrary"},
                row | {"source": {"app": "main", "engine": "b"*40}},
                row | {"originals": [row["originals"][0] | {"filename": "../../foreign.jar"}]},
                row | {"packages": [{"crate": "sample", "asset": {"kind": "retained",
                                                                 "path": "../foreign.zip", "sha256": "c"*64}}]},
                row | {"packages": [{"crate": "sample", "asset": {"kind": "original", "version": "unknown"}}]},
                row | {"tasks": [row["tasks"][0] | {"scenario": "tests/scenarios/../client/other.txt"}]},
                row | {"tasks": [row["tasks"][0], row["tasks"][0]]},
                row | {"tasks": [row["tasks"][0] | {"kind": "stock"}]},
        ]:
            with self.subTest(bad=bad), self.assertRaises(vm.RecoveryError):
                self.plan(bad)

    def test_public_checkpoint_verification_checks_both_exact_pins_without_credentials(self):
        row = example()
        row["source"] |= {"app_ref": "refs/heads/recover/app-final",
                          "engine_ref": "refs/heads/recover/engine-final"}
        self.assertEqual(self.plan(row), row)
        bad = example()
        bad["source"]["app_ref"] = "refs/heads/recover/only-one"
        with self.assertRaises(vm.RecoveryError):
            self.plan(bad)
        for invalid in ("main", "refs/heads/../main", "refs/heads/no.lock", "refs/heads/a//b"):
            changed = example()
            changed["source"] |= {"app_ref": invalid, "engine_ref": "refs/heads/frozen"}
            with self.subTest(invalid=invalid), self.assertRaises(vm.RecoveryError):
                self.plan(changed)
        calls = []
        def remote(args, **kwargs):
            env = kwargs["env"]
            self.assertEqual(env["GIT_TERMINAL_PROMPT"], "0")
            self.assertEqual(env["GIT_CONFIG_GLOBAL"], "/dev/null")
            self.assertNotIn("GIT_CONFIG_COUNT", env)
            self.assertNotIn("GIT_DIR", env)
            self.assertNotIn("GH_TOKEN", env)
            self.assertIn("credential.helper=", args)
            self.assertIn("http.extraHeader=", args)
            self.assertIn("ls-remote", args)
            calls.append(args[-2])
            return ("a"*40 if args[-2] == vm.APP_PUBLIC else "b"*40) + "\t" + args[-1]
        with patch.dict(os.environ, {"GIT_CONFIG_COUNT": "1", "GIT_DIR": "/fake", "GH_TOKEN": "synthetic-test-only"}), patch.object(vm, "run", side_effect=remote):
            self.assertTrue(vm.verify_public_refs(row))
        self.assertEqual(calls, [vm.APP_PUBLIC, vm.ENGINE_PUBLIC])
        with patch.object(vm, "run", return_value="c"*40 + "\trefs/heads/recover/app-final"):
            with self.assertRaises(vm.RecoveryError):
                vm.verify_public_refs(row)

    def test_duplicate_json_and_symlinks_rejected(self):
        self.plan_path.write_text('{"format":1,"format":1}')
        with self.assertRaises(vm.RecoveryError):
            vm.load_json(self.plan_path)
        foreign = self.cache / "foreign"
        foreign.mkdir()
        (self.cache / "link").symlink_to(foreign, target_is_directory=True)
        with self.assertRaises(vm.RecoveryError):
            vm.below(self.cache, "link/anything")

    def test_ready_cache_requires_actual_artifact_bytes_and_matching_identity(self):
        stage = self.cache / "kit"
        stage.mkdir()
        exe = stage / "bin"
        exe.write_bytes(b"real")
        identity = {"source": "one"}
        row = vm.finish_artifacts(stage, identity, ["bin"], {"kind": "compiled"})
        self.assertEqual(vm.artifact_receipt(stage, identity, ["bin"]), row)
        self.assertIsNone(vm.artifact_receipt(stage, {"source": "other"}, ["bin"]))
        exe.write_bytes(b"fake")
        self.assertIsNone(vm.artifact_receipt(stage, identity, ["bin"]))
        exe.write_bytes(b"real")
        vm.atomic_json(stage / ".receipt.json", {"identity": identity, "artifacts": {"bin": {}}})
        self.assertIsNone(vm.artifact_receipt(stage, identity, ["bin"]))
        (stage / ".receipt.json").unlink()
        self.assertIsNone(vm.artifact_receipt(stage, identity, ["bin"]))

    def test_atomic_publication_uses_completed_owned_directory(self):
        target = self.cache / "ready"
        target.mkdir()
        (target / "old").write_text("previous")
        staged = self.cache / "stage"
        staged.mkdir()
        (staged / "artifact").write_text("new")
        vm.finish_artifacts(staged, {"tree": "one"}, ["artifact"], {"kind": "test"})
        vm.publish_directory(staged, target)
        self.assertFalse(staged.exists())
        self.assertFalse((target / "old").exists())
        self.assertTrue(vm.artifact_receipt(target, {"tree": "one"}, ["artifact"]))
        self.assertFalse(list(self.cache.glob(".vm-recovery-invalid-*")))

    def test_offline_cache_never_downloads_corrupt_input(self):
        archive = self.cache / "artifact.jar"
        archive.write_bytes(b"exact")
        pin = hashlib.sha256(b"exact").hexdigest()
        with patch.object(vm, "run", side_effect=AssertionError("network invoked")):
            self.assertEqual(vm.download("https://example.invalid/file", archive, pin, offline=True), archive)
            archive.write_bytes(b"wrong")
            with self.assertRaises(vm.RecoveryError):
                vm.download("https://example.invalid/file", archive, pin, offline=True)

    def test_original_recovery_uses_only_verified_local_reference(self):
        data = b"synthetic original software bytes"
        retained = self.cache / "reference.jar"
        retained.write_bytes(data)
        pin = {"version": "release1", "filename": "sample.jar",
               "sha256": hashlib.sha256(data).hexdigest()}
        metadata = {"version": "release1", "filename": "sample.jar",
                    "sha512": hashlib.sha512(data).hexdigest(), "size": len(data)}
        pin["metadata"] = metadata
        def cached(row, args):
            self.assertEqual(row, metadata)
            self.assertFalse(args.fetch)
            return retained
        intake = SimpleNamespace(validate=lambda row: None, cached=cached)
        with patch.dict(sys.modules, {"port_intake": intake}):
            found, receipt = vm.original(self.cache, pin, offline=False)
        self.assertEqual(vm.digest(found), pin["sha256"])
        self.assertEqual(receipt, metadata)
        # Any missing original is a blocker, not an external download.
        found.unlink()
        def missing(row, args):
            self.assertFalse(args.fetch)
            raise vm.RecoveryError("no authorized local original")
        intake.cached = missing
        with patch.dict(sys.modules, {"port_intake": intake}), self.assertRaises(vm.RecoveryError):
            vm.original(self.cache, pin, offline=False)

    def test_old_client_source_missing_never_fetches_even_online(self):
        with patch.object(vm, "fetch_json", side_effect=AssertionError("external archive lookup")), \
             patch.object(vm, "download", side_effect=AssertionError("external archive download")):
            with self.assertRaises(vm.RecoveryError):
                vm.mojang(self.cache, "1.20.1", "client", False, vm.CAVES_CLIENT_SHA)

    def test_single_worker_refuses_another_coordinator(self):
        with vm.single_worker(self.cache):
            owner = vm.LOCK_FD
            self.assertIsNotNone(owner)
            with self.assertRaises(vm.RecoveryError):
                with vm.single_worker(self.cache):
                    self.fail("duplicate coordinator acquired shared cache")
            self.assertEqual(vm.LOCK_FD, owner)
        self.assertIsNone(vm.LOCK_FD)

    def test_interrupted_status_never_turns_into_test_pass(self):
        plan = example()
        (self.cache / "tests/scenarios").mkdir(parents=True)
        (self.cache / plan["tasks"][0]["scenario"]).write_text("actual explicit fixture\n")
        with patch.object(vm, "ROOT", self.cache):
            state = vm.Status(self.cache, plan, "tree")
            self.assertEqual(state.stage("mod", lambda: ("artifact", {"actual": True})), "artifact")
            with self.assertRaises(vm.RecoveryError):
                state.stage("failed", lambda: (_ for _ in ()).throw(vm.RecoveryError("failure")))
            state.value["phases"]["crashed"] = {"state": "running"}
            state.save()
            resumed = vm.Status(self.cache, plan, "tree")
            self.assertEqual(resumed.value["phases"]["mod"]["state"], "previously_ready_unchecked")
            self.assertEqual(resumed.value["phases"]["failed"]["state"], "incomplete")
            self.assertEqual(resumed.value["phases"]["crashed"]["state"], "interrupted")
            self.assertEqual(resumed.value["qualification"], "not executed by bootstrap")
            self.assertNotIn("status", resumed.value["test_plan"][0])

    def test_actual_mmc_identity_and_exact_cohort(self):
        blob = bytearray(20)
        blob[:6] = b"\x7fELF\x02\x01"
        blob[18:20] = b"\x3e\x00"
        artifact = self.cache / "sample.mmc"
        with zipfile.ZipFile(artifact, "w") as bundle:
            bundle.writestr("mod.json", json.dumps({"id": "sample", "abi": 1}))
            bundle.writestr("linux-x86_64.so", bytes(blob))
        vm.mmc(artifact, "sample")
        with self.assertRaises(vm.RecoveryError):
            vm.mmc(artifact, "another")
        expected = vm.digest(artifact)
        cohort, receipt = vm.cohort(self.cache, ["sample"], {"sample": (artifact, expected)})
        self.assertEqual(vm.digest(cohort / "sample.mmc"), expected)
        self.assertEqual(vm.cohort(self.cache, ["sample"], {"sample": (artifact, expected)}), (cohort, receipt))
        artifact.write_bytes(b"changed")
        with self.assertRaises(vm.RecoveryError):
            vm.cohort(self.cache, ["sample"], {"sample": (artifact, expected)})

    def test_typed_package_invocation_no_injected_command(self):
        row = {"crate": "sample", "features": ["example"], "include_registry_mappings": True,
               "server_asset_copies": {"assets/sample/input": "data/sample/output"}}
        command, stdin = vm.pack_command(row, self.cache / "assets.zip", None, self.cache / "out")
        args = json.loads(stdin)
        self.assertEqual(args["Crate"], "sample")
        self.assertTrue(args["Locked"])
        self.assertTrue(args["IncludeRegistryMappings"])
        self.assertEqual(args["Features"], ["example"])
        self.assertEqual(args["ServerAssetCopies"], row["server_asset_copies"])
        self.assertNotIn(self.cache.as_posix(), " ".join(command))


if __name__ == "__main__":
    unittest.main()
