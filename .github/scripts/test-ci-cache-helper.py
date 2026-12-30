#!/usr/bin/env python3
"""CI regression tests for local source freshness against restored Cargo artifacts."""

from __future__ import annotations

import importlib.util
import os
import subprocess
import tempfile
import time
import tomllib
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("ci_cache_helper", HERE / "ci-cache-helper.py")
assert SPEC is not None and SPEC.loader is not None
cache = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cache)
OLD = 1_577_836_800_000_000_000
REFERENCE = OLD + 60_000_000_000


def git(root: Path, *args: str) -> str:
    return subprocess.check_output(["git", "-C", str(root), *args],
                                   text=True, stderr=subprocess.STDOUT)


def write(root: Path, name: str, text: str) -> Path:
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def age(path: Path, mtime: int) -> None:
    os.utime(path, ns=(mtime, mtime))


class CacheFreshness(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve() / "checkout"
        self.root.mkdir()
        git(self.root, "init", "-q")

    def put_reference(self, mtime: int = REFERENCE) -> tuple[Path, Path]:
        target = self.root / "target/debug"
        reference = write(target, "build/dependency/dep-info", "immutable cache fixture")
        age(reference, mtime)
        return target, reference

    def test_refresh_deleted_new_and_unchanged_sources_and_nested_generated_inputs(self) -> None:
        target, reference = self.put_reference()
        changed = write(self.root, "api/src/lib.rs", "old")
        unchanged = write(self.root, "api/Cargo.toml", "same")
        deleted = write(self.root, "api/src/removed.rs", "remove")
        git(self.root, "add", "api")
        changed.write_text("new", encoding="utf-8")
        git(self.root, "rm", "-f", "api/src/removed.rs")
        new = write(self.root, "api/src/added.rs", "added")
        git(self.root, "add", "api")
        self.assertFalse(deleted.exists())

        owner = self.root / "engine/pumpkin"
        owner.mkdir(parents=True)
        git(owner, "init", "-q")
        native = write(owner, "src/lib.rs", "owner code")
        git(owner, "add", "src/lib.rs")
        git(owner, "-c", "user.name=CI", "-c", "user.email=ci@example.invalid", "commit", "-qm", "owner")
        git(self.root, "add", "engine/pumpkin")
        generated = owner / "assets/datapack"
        data = write(generated, "data/minecraft/recipe.json", "{}")
        outside = write(self.root.parent, "unchanged-link-target", "external")
        link = self.root / "tracked-link"
        link.symlink_to(outside)
        git(self.root, "add", "tracked-link")
        for path in (changed, unchanged, new, native, data, changed.parent,
                     generated, data.parent, outside):
            age(path, OLD)
        body, original_mtime = reference.read_bytes(), reference.stat().st_mtime_ns
        cache.refresh_local_mtimes([target], [self.root, owner], [generated])
        for path in (changed, unchanged, new, native, data, changed.parent, generated, data.parent):
            self.assertGreater(path.stat().st_mtime_ns, original_mtime, path)
        self.assertEqual(outside.stat().st_mtime_ns, OLD)
        self.assertEqual(reference.stat().st_mtime_ns, original_mtime)
        self.assertEqual(reference.read_bytes(), body)
        self.assertEqual(changed.read_text(), "new")
        self.assertEqual(new.read_text(), "added")

    def test_no_target_reference_does_not_touch_inputs(self) -> None:
        source = write(self.root, "api.rs", "content")
        git(self.root, "add", "api.rs")
        age(source, OLD)
        target = self.root / "target/debug"
        target.mkdir(parents=True)
        cache.refresh_local_mtimes([target], [self.root], [])
        self.assertEqual(source.stat().st_mtime_ns, OLD)
        cache.refresh_local_mtimes([self.root / "missing"], [self.root], [])
        self.assertEqual(source.stat().st_mtime_ns, OLD)

    def test_future_target_reference_refuses_before_touching_sources(self) -> None:
        target, reference = self.put_reference(time.time_ns() + 60_000_000_000)
        source = write(self.root, "api.rs", "content")
        git(self.root, "add", "api.rs")
        age(source, OLD)
        with self.assertRaisesRegex(ValueError, "not earlier than the current clock"):
            cache.refresh_local_mtimes([target], [self.root], [])
        self.assertEqual(source.stat().st_mtime_ns, OLD)
        self.assertGreater(reference.stat().st_mtime_ns, time.time_ns())

    def test_missing_tracked_file_refuses_instead_of_silently_skipping(self) -> None:
        target, _ = self.put_reference()
        source = write(self.root, "api.rs", "content")
        missing = write(self.root, "missing.rs", "removed without index update")
        git(self.root, "add", "api.rs", "missing.rs")
        missing.unlink()
        age(source, OLD)
        with self.assertRaises(FileNotFoundError):
            cache.refresh_local_mtimes([target], [self.root], [])
        self.assertEqual(source.stat().st_mtime_ns, OLD)

    def test_generated_alias_and_target_overlap_refuse_before_mutation(self) -> None:
        target, reference = self.put_reference()
        source = write(self.root, "api.rs", "content")
        git(self.root, "add", "api.rs")
        age(source, OLD)
        outside = self.root.parent / "real-generated"
        outside.mkdir()
        alias = self.root / "generated-alias"
        alias.symlink_to(outside, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "regular generated input directory"):
            cache.refresh_local_mtimes([target], [self.root], [alias])
        with self.assertRaisesRegex(ValueError, "overlaps the cached Cargo target"):
            cache.refresh_local_mtimes([target], [self.root], [target])
        self.assertEqual(source.stat().st_mtime_ns, OLD)
        self.assertEqual(reference.stat().st_mtime_ns, REFERENCE)

    def test_historical_checkout_exit_traps_preserve_failures(self) -> None:
        workflow = (HERE.parent / "workflows/ci.yml").read_text(encoding="utf-8")
        traps = []
        step = None
        for line in workflow.splitlines():
            text = line.strip()
            if text.startswith("- name: "):
                step = text.removeprefix("- name: ")
            elif text.startswith("trap 'rc=$?;"):
                traps.append((step, text))
        self.assertEqual([name for name, _ in traps], [
            "Test the Animal Dictionary with three clients on the matching server",
            "Check Alex's Mobs collision, snowfall and player-handedness host calls",
            "Test Enderiophage eggs and effect expiry before and after the change",
            "Check paid Backpack Tool Swapper key cycle across cold restart",
            "Verify Alex's Mobs combat against the matching server",
        ])
        self.assertEqual(len(traps), 5)
        self.assertEqual(len({trap for _, trap in traps}), 1)
        restore = 'git checkout --quiet --detach "$merged"'
        refresh = ('python3 -B "$RUNNER_TEMP/mmc-ci-cache-helper.py" refresh-local-mtimes '
                   '--target-root engine/target/debug --source-root . --source-root engine/pumpkin '
                   '--generated-root engine/pumpkin/assets/datapack')
        for name, original in traps:
            self.assertEqual(original.count(restore), 1)
            self.assertEqual(original.count(refresh), 1)
            trap = original.replace(restore, "restore").replace(refresh, "refresh")
            for prior in (0, 7):
                for restore_code, refresh_code in ((0, 0), (3, 0), (0, 4)):
                    with self.subTest(step=name, prior=prior, restore=restore_code, refresh=refresh_code):
                        script = (
                            "set -euo pipefail\n"
                            f"restore() {{ echo restore; return {restore_code}; }}\n"
                            f"refresh() {{ echo refresh; return {refresh_code}; }}\n"
                            f"{trap}\nexit {prior}\n"
                        )
                        result = subprocess.run(["bash", "-c", script], cwd=self.root,
                                                capture_output=True, text=True)
                        self.assertEqual(result.returncode, prior or int(bool(restore_code or refresh_code)),
                                         result.stderr)
                        self.assertEqual(result.stdout.splitlines(),
                                         ["restore"] if restore_code else ["restore", "refresh"])

    def test_real_offline_cargo_path_dependency_recompiled_after_backdated_abi_change(self) -> None:
        write(self.root, "Cargo.toml", '[workspace]\nmembers = ["api", "host"]\nresolver = "2"\n')
        write(self.root, "api/Cargo.toml",
              '[package]\nname = "mmc-cache-fixture-api"\nversion = "0.1.0"\nedition = "2024"\n')
        write(self.root, "host/Cargo.toml",
              '[package]\nname = "mmc-cache-fixture-host"\nversion = "0.1.0"\nedition = "2024"\n'
              '[dependencies]\nmmc-cache-fixture-api = { path = "../api" }\n')
        api = write(self.root, "api/src/lib.rs", "pub struct V1;\n")
        host = write(self.root, "host/src/lib.rs", "pub fn value() -> mmc_cache_fixture_api::V1 { mmc_cache_fixture_api::V1 }\n")
        git(self.root, "add", "Cargo.toml", "api", "host")

        # CI already selected and restored this toolchain for Engine Clippy.
        # Do not request/install one here, or use the project target.
        channel = tomllib.loads((HERE.parents[1] / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
        installed = subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        self.assertTrue(any(line.split()[0] == channel or line.split()[0].startswith(channel + "-")
                            for line in installed.splitlines() if line.strip()), installed)
        cmd = ["cargo", "+" + channel, "check", "--offline", "--workspace", "--target-dir",
               str(self.root / "target")]
        env = os.environ.copy()
        for name in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
            env.pop(name, None)
        env["CARGO_NET_OFFLINE"] = "true"

        def check() -> str:
            result = subprocess.run(cmd, cwd=self.root, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            return result.stdout + result.stderr

        check()
        target = self.root / "target/debug"
        reference = cache._newest_cache_reference([target])
        self.assertIsNotNone(reference)
        # Both changed files are now older than the previous actual compile,
        # reproducing the old stamping error without depending on a failing run.
        api.write_text("pub struct V1;\npub struct V3;\n", encoding="utf-8")
        host.write_text("pub fn value() -> mmc_cache_fixture_api::V3 { mmc_cache_fixture_api::V3 }\n",
                        encoding="utf-8")
        git(self.root, "add", "api/src/lib.rs", "host/src/lib.rs")
        age(api, OLD)
        age(host, OLD)
        self.assertLess(api.stat().st_mtime_ns, reference)
        cache.refresh_local_mtimes([target], [self.root], [])
        self.assertGreater(api.stat().st_mtime_ns, reference)
        output = check()
        self.assertIn("Checking mmc-cache-fixture-api", output)
        self.assertIn("Checking mmc-cache-fixture-host", output)


if __name__ == "__main__":
    unittest.main(verbosity=2)
