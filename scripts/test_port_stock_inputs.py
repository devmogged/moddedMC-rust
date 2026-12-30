"""Private stock input recovery on a tiny pinned fixture."""

from contextlib import redirect_stdout
import ast
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from unittest.mock import patch

import mmc_port
import port_stock_inputs as stock


class StockInputVersionPins(unittest.TestCase):
    def test_stock_pins_match_current_companion_release(self):
        # Scripts CI includes the independent stock-smoke runtime definition
        # but not companion/. Cross-check the pinned release without fetching
        # a lazy sparse-checkout blob or importing the smoke script.
        scripts = Path(__file__).resolve().parent
        smoke = ast.parse((scripts / "check_prebuilt_stock_smoke.py").read_text(encoding="utf-8"))
        runtime, = [ast.literal_eval(node.value)
                    for node in smoke.body if isinstance(node, ast.Assign)
                    if any(isinstance(target, ast.Name) and target.id == "RUNTIME"
                           for target in node.targets)]
        self.assertEqual(runtime["minecraft"], "26.4.1")
        properties = scripts.parent / "companion/gradle.properties"
        if properties.is_file():
            version, = [line.split("=", 1)[1] for line in properties.read_text().splitlines()
                        if line.startswith("minecraft_version=")]
            self.assertEqual(version, "26.4.1")
        # Exact client and asset-index metadata from the release's pinned Mojang
        # version JSON, not an ambient cache or an asset download.
        expected = {
            "CLIENT": ("26.4.1/minecraft-client.jar", 42629497,
                       "c51ee711a01fe08367403248f57ab6be85b372ac"),
            "INDEX": ("assets/indexes/26.4.1-36.json", 626816,
                      "0ce67b61b37acccf33b9851b92095c2b8343f9a9"),
        }
        source = ast.parse(Path(stock.__file__).read_text(encoding="utf-8"))
        literals = {target.id: ast.literal_eval(node.value)
                    for node in source.body if isinstance(node, ast.Assign)
                    for target in node.targets
                    if isinstance(target, ast.Name) and target.id in expected}
        self.assertEqual(literals, expected)
        self.assertEqual({name: getattr(stock, name) for name in expected}, expected)
        self.assertEqual(stock._part_name("ab"), "0ce67b61b37acccf33b9851b92095c2b8343f9a9-ab.part")


class StockInputs(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.home, self.output = root / "source", root / "output"
        self.loom = self.home / stock.LOOM

        def write(name, data):
            path = self.loom / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            return name, len(data), hashlib.sha1(data).hexdigest()

        digest = hashlib.sha1(b"sound").hexdigest()
        obj = dict(hash=digest, size=5)
        index = json.dumps(dict(objects={"a": obj, "alias": obj})).encode()
        self.enterContext(patch.object(stock, "INDEX", write(stock.INDEX[0], index)))
        self.enterContext(patch.object(stock, "CLIENT", write(stock.CLIENT[0], b"client")))
        self.obj = self.loom / write(f"assets/objects/{digest[:2]}/{digest}", b"sound")[0]

    @staticmethod
    def _isolated_git(exercise):
        # Reuse the two-disposable-repository sentinel. No ambient caller
        # index, object store, template or config reaches a mutating test.
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(exercise)

    def test_stage_only_verified_files_and_refuse_replacement(self):
        (self.home / "gradle.properties").write_text("private")
        (self.loom / "unrelated").write_text("unrelated")
        stock.stage(self.home, self.output)
        self.assertEqual(stock.verify(self.output)["objects_verified"], 1)
        self.assertEqual(sum(p.is_file() for p in self.output.rglob("*")), 3)
        with self.assertRaises(ValueError):
            stock.stage(self.home, self.output)
        with self.assertRaises(ValueError):
            stock.stage(self.home, self.home / "nested")

    def test_missing_and_same_size_damage_do_not_publish(self):
        self.obj.unlink()
        (self.loom / stock.CLIENT[0]).write_bytes(b"broken")
        report = stock.inspect(self.home)
        self.assertEqual((report["missing"], report["changed"]), (1, 1))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            stock.stage(self.home, self.output)
        self.assertFalse(self.output.exists())

    def test_legacy_stock_paths_cannot_satisfy_current_release(self):
        # Move only disposable fixture bytes into the old release's names.
        for current, legacy in ((stock.CLIENT[0], "26.3/minecraft-client.jar"),
                                (stock.INDEX[0], "assets/indexes/26.3-34.json")):
            target = self.loom / legacy
            target.parent.mkdir(parents=True, exist_ok=True)
            (self.loom / current).rename(target)
        report = stock.inspect(self.home)
        self.assertFalse(report["client_verified"])
        self.assertFalse(report["index_verified"])
        self.assertEqual(report["missing"], 2)
        self.assertEqual(set(report["missing_sample"]), {stock.CLIENT[0], stock.INDEX[0]})
        with self.assertRaisesRegex(ValueError, "incomplete"):
            stock.verify(self.home)

    def test_staging_inside_a_checkout_requires_ignored_storage(self):
        self._isolated_git(lambda _root: self._exercise_staging_inside_a_checkout_requires_ignored_storage())

    def _exercise_staging_inside_a_checkout_requires_ignored_storage(self):
        subprocess.run(["git", "init", "-q", str(self.output.parent)], check=True)
        with self.assertRaisesRegex(ValueError, "ignored storage"):
            stock.stage(self.home, self.output)
        (self.output.parent / ".gitignore").write_text("/output/\n")
        with patch.object(stock, "inspect", wraps=stock.inspect) as inspect:
            with self.assertRaisesRegex(ValueError, "ignored storage"):
                stock.stage(self.home, self.output)
            inspect.assert_not_called()
        self.assertFalse(self.output.exists())
        self.output.mkdir()
        self.output = self.output / "private"
        stock.stage(self.home, self.output)
        self.assertEqual(stock.verify(self.output)["objects_verified"], 1)

    def test_private_parts_transfer_only_objects_and_resume_without_replacement(self):
        (self.home / "gradle.properties").write_text("private")
        (self.loom / "unrelated").write_text("not an object")
        out = io.StringIO()
        with redirect_stdout(out):
            rc = mmc_port.main(["stock-inputs", "--gradle-home", str(self.home), "--export-assets", str(self.output)])
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out.getvalue())["parts_exported"], 1)
        part, = self.output.iterdir()
        original = self.obj.read_bytes()
        self.assertEqual(part.read_bytes(), original)
        self.obj.unlink()
        args = ["stock-inputs", "--gradle-home", str(self.home), "--restore-assets", str(self.output)]

        def restore(expected):
            out = io.StringIO()
            with redirect_stdout(out):
                self.assertEqual(mmc_port.main(args), expected)
            return json.loads(out.getvalue())

        prefix = self.obj.name[:2]
        for bad in (b"cut", b"wrong", original + b"extra"):
            part.write_bytes(bad)
            result = restore(1)
            self.assertEqual(result["invalid_parts"], [prefix])
            self.assertEqual(result["required_parts"], [prefix])
            self.assertFalse(self.obj.exists())
        part.write_bytes(original)
        result = restore(1)  # Wrapper still missing.
        self.assertEqual((result["objects_restored"], result["objects_verified"]), (1, 1))
        self.assertEqual(self.obj.read_bytes(), original)
        with patch.object(stock, "wrapper_present", return_value=True):
            self.assertEqual(restore(0)["objects_restored"], 0)
        self.obj.write_bytes(b"wrong")
        with self.assertRaisesRegex(ValueError, "cannot overwrite"):
            stock.inspect(self.home, restore=self.output)
        self.assertEqual(self.obj.read_bytes(), b"wrong")

    def test_parts_require_both_pins_and_private_paths(self):
        self._isolated_git(lambda _root: self._exercise_parts_require_both_pins_and_private_paths())

    def _exercise_parts_require_both_pins_and_private_paths(self):
        stock.stage(self.home, self.output, assets_only=True)
        part, = self.output.iterdir()
        self.obj.unlink()
        for name in (stock.CLIENT[0], stock.INDEX[0]):
            target = self.loom / name
            data = target.read_bytes()
            target.unlink()
            with self.assertRaisesRegex(ValueError, "pinned index and client"):
                stock.inspect(self.home, restore=self.output)
            self.assertFalse(self.obj.exists())
            target.write_bytes(data)
        subprocess.run(["git", "init", "-q", str(self.home.parent)], check=True)
        with self.assertRaisesRegex(ValueError, "ignored storage"):
            stock.inspect(self.home, restore=self.output)
        self.assertFalse(self.obj.exists())
        with self.assertRaisesRegex(ValueError, "ignored storage"):
            stock.stage(self.home, self.home.parent / "exposed", assets_only=True)
        (self.home.parent / ".gitignore").write_text("/source/\n")
        original = part.rename(self.output / "unrelated")
        try:
            part.symlink_to(original)
        except OSError as exc:
            self.skipTest(str(exc))
        with self.assertRaisesRegex(ValueError, "linked"):
            stock.inspect(self.home, restore=self.output)
        self.assertFalse(self.obj.exists())

    def test_restore_privacy_uses_actual_checkout_and_local_ignore_rules(self):
        self._isolated_git(self._exercise_restore_privacy)

    def _exercise_restore_privacy(self, root):
        # The only payload is the tiny synthetic fixture created by setUp.
        stock.stage(self.home, self.output, assets_only=True)
        self.obj.unlink()
        checkout = self.home.parent
        other = root / "other"
        other.mkdir()
        for repo in (checkout, other):
            subprocess.run(["git", "init", "-q", str(repo)], check=True)
        other_exclude = other / ".git/info/exclude"
        other_exclude.parent.mkdir(parents=True, exist_ok=True)
        other_exclude.write_text("/source/\n")

        def ignored(env):
            return subprocess.run(["git", "-C", str(checkout), "check-ignore", "-q", "--", "source/"],
                                  env=env, capture_output=True).returncode

        self.assertEqual(ignored(dict(os.environ)), 1)
        redirected = {"GIT_DIR": str(other / ".git"), "GIT_WORK_TREE": str(checkout)}
        # An unrelated git directory can supply its ignore rules for this
        # real working tree. Never authorize a local write from that result.
        self.assertEqual(ignored(dict(os.environ, **redirected)), 0)
        with patch.dict(os.environ, redirected):
            with self.assertRaisesRegex(ValueError, "ambient Git"):
                stock.inspect(self.home, restore=self.output)
            with self.assertRaisesRegex(ValueError, "ambient Git"):
                stock._private_directory(root / "outside")
        self.assertFalse(self.obj.exists())

        with patch.dict(os.environ, {"git_work_tree": str(checkout)}):
            with self.assertRaisesRegex(ValueError, "ambient Git"):
                stock.inspect(self.home, restore=self.output)
        self.assertFalse(self.obj.exists())

        transient = root / "transient-excludes"
        transient.write_text("/source/\n")
        config = {"GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "core.excludesFile",
                  "GIT_CONFIG_VALUE_0": str(transient)}
        self.assertEqual(ignored(dict(os.environ, **config)), 0)
        with patch.dict(os.environ, config):
            with self.assertRaisesRegex(ValueError, "ignored storage"):
                stock.inspect(self.home, restore=self.output)
        self.assertFalse(self.obj.exists())

        # Persistent checkout-local excludes remain valid.
        local_exclude = checkout / ".git/info/exclude"
        local_exclude.parent.mkdir(parents=True, exist_ok=True)
        local_exclude.write_text("/source/\n")
        restored = stock.inspect(self.home, restore=self.output)
        self.assertEqual(restored["objects_restored"], 1)
        self.assertEqual(self.obj.read_bytes(), b"sound")

    def test_private_storage_proof_accepts_an_owned_linked_worktree(self):
        self._isolated_git(self._exercise_linked_worktree)

    def _exercise_linked_worktree(self, root):
        checkout, linked = root / "checkout", root / "linked"
        checkout.mkdir()

        def git(*args):
            subprocess.run(["git", "-C", str(checkout), *args], check=True, capture_output=True)

        git("init", "-q", "-b", "main")
        (checkout / ".gitignore").write_text("/cache/\n")
        git("add", ".gitignore")
        git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "ignore")
        git("worktree", "add", "-b", "linked", str(linked), "main")
        self.assertTrue((linked / ".git").is_file())
        cache = linked / "cache"
        cache.mkdir()
        output = cache / "parts"
        self.assertEqual(stock.stage(self.home, output, assets_only=True)["parts_exported"], 1)
        self.assertEqual(next(output.iterdir()).read_bytes(), b"sound")

    def test_restore_preflights_all_needed_targets_before_any_publication(self):
        self._isolated_git(self._exercise_nested_restore)

    def _exercise_nested_restore(self, _root):
        extra_data = b"new"
        digest = hashlib.sha1(extra_data).hexdigest()
        self.assertNotEqual(digest[:2], self.obj.name[:2])
        extra = self.loom / stock._object_name(digest)
        extra.parent.mkdir(parents=True)
        extra.write_bytes(extra_data)
        index_path = self.loom / stock.INDEX[0]
        index = json.loads(index_path.read_bytes())
        index["objects"]["more"] = dict(hash=digest, size=len(extra_data))
        raw = json.dumps(index).encode()
        index_path.write_bytes(raw)
        objects = {self.obj: self.obj.read_bytes(), extra: extra_data}
        with patch.object(stock, "INDEX", (stock.INDEX[0], len(raw), hashlib.sha1(raw).hexdigest())):
            stock.stage(self.home, self.output, assets_only=True)
            for path in objects:
                path.unlink()
            checkout = self.home.parent
            subprocess.run(["git", "init", "-q", str(checkout)], check=True)
            (checkout / ".gitignore").write_text("/source/\n")
            # The ignored outer home is valid, but the last needed prefix
            # belongs to a new nested checkout. No earlier prefix may publish.
            nested = max(objects, key=lambda path: path.parent.name)
            subprocess.run(["git", "init", "-q", str(nested.parent)], check=True)
            with self.assertRaisesRegex(ValueError, "nested Git checkout"):
                stock.inspect(self.home, restore=self.output)
            self.assertTrue(all(not path.exists() for path in objects))

            # A complete prefix is never a write target: its nested marker
            # need not prevent recovery of the independent missing prefix.
            nested.write_bytes(objects[nested])
            report = stock.inspect(self.home, restore=self.output)
            self.assertEqual((report["objects_restored"], report["objects_verified"]), (1, 2))
            self.assertEqual({path: path.read_bytes() for path in objects}, objects)

    def test_partial_transfer_publishes_only_verified_bytes_and_resumes(self):
        digest = hashlib.sha1(b"new").hexdigest()
        self.assertNotEqual(digest[:2], self.obj.name[:2])
        extra = self.loom / stock._object_name(digest)
        extra.parent.mkdir(parents=True)
        extra.write_bytes(b"new")
        idx = self.loom / stock.INDEX[0]
        index = json.loads(idx.read_bytes())
        index["objects"]["more"] = dict(hash=digest, size=3)
        raw = json.dumps(index).encode()
        idx.write_bytes(raw)
        with patch.object(stock, "INDEX", (stock.INDEX[0], len(raw), hashlib.sha1(raw).hexdigest())):
            stock.stage(self.home, self.output, assets_only=True)
            extra.unlink()
            self.obj.unlink()
            part = self.output / stock._part_name(digest[:2])
            held = part.rename(self.home / "held")
            report = stock.inspect(self.home, restore=self.output)
            self.assertEqual(report["required_parts"], [digest[:2]])
            self.assertEqual(report["objects_restored"], 1)
            self.assertFalse(extra.exists())
            with self.assertRaisesRegex(ValueError, "incomplete"):
                stock.verify(self.home)
            held.rename(part)
            self.assertEqual(stock.inspect(self.home, restore=self.output)["objects_restored"], 1)
            self.assertEqual(stock.verify(self.home)["objects_verified"], 2)

    def test_concurrent_restore_cannot_replace_an_object_or_leave_temporary_files(self):
        stock.stage(self.home, self.output, assets_only=True)
        self.obj.unlink()
        def publish_other(_source, target):
            target.write_bytes(b"other")
            raise FileExistsError

        with patch.object(stock.os, "link", side_effect=publish_other):
            report = stock.inspect(self.home, restore=self.output)
        self.assertEqual((report["changed"], report["objects_restored"]), (1, 0))
        self.assertEqual(list(self.obj.parent.iterdir()), [self.obj])
        self.assertEqual(self.obj.read_bytes(), b"other")

    def test_cached_plan_cannot_boot_after_worker_asset_loss(self):
        import importer_cohort as cohort

        for name in ("gradle-9.9.1-bin.zip.ok", "gradle-9.9.1/lib/gradle-launcher-9.9.1.jar"):
            path = self.home / stock.DIST / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        stock.verify_worker(self.home)
        self.obj.unlink()
        kit = (None, [], None, None, None, self.home, None, None)
        with (patch.object(cohort, "clean"), patch.object(cohort, "prep", return_value=kit),
              patch.object(cohort.subprocess, "Popen") as launch):
            with self.assertRaisesRegex(ValueError, "1 missing"):
                cohort.execute(dict(kind="stock"), None, self.output, self.home, "1" * 40)
            launch.assert_not_called()

    def test_wrong_index_is_never_parsed(self):
        (self.loom / stock.INDEX[0]).write_bytes(b"!" * stock.INDEX[1])
        report = stock.inspect(self.home)
        self.assertIsNone(report["objects_expected"])
        self.assertFalse(report["index_verified"])
        with self.assertRaisesRegex(ValueError, "incomplete"):
            stock.verify(self.home)

    def test_linked_object_rejected_even_if_contents_match(self):
        target = self.obj.rename(self.home / "outside")
        try:
            self.obj.symlink_to(target)
        except OSError as exc:
            self.skipTest(str(exc))
        with self.assertRaisesRegex(ValueError, "linked"):
            stock.stage(self.home, self.output)
        self.assertFalse(self.output.exists())

    def test_game_files_do_not_imply_a_provisioned_wrapper(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = mmc_port.main(["stock-inputs", "--gradle-home", str(self.home)])
        self.assertEqual(rc, 1)
        self.assertFalse(json.loads(out.getvalue())["wrapper_present"])

    def test_auto_recover_verifies_sha256_repairs_corruption_and_is_idempotent(self):
        import tarfile

        archive = self.home.parent / "stock-bundle.tar.gz"
        with tarfile.open(archive, "w:gz") as tf:
            for item in sorted(p for p in self.home.rglob("*") if p.is_file()):
                tf.add(item, arcname=item.relative_to(self.home).as_posix())
        archive_sha = hashlib.sha256(archive.read_bytes()).hexdigest()

        fresh_home = self.home.parent / "fresh-worker-home"
        # Mismatched SHA-256 must fail before extracting any files.
        with self.assertRaisesRegex(ValueError, "SHA-256 checksum mismatch"):
            stock.auto_recover(fresh_home, archive_path=archive, expected_sha256="0" * 64)
        self.assertFalse((fresh_home / stock.LOOM).exists())

        # Valid pinned archive recovers everything atomically and writes .stock-ready.json.
        res = stock.auto_recover(fresh_home, archive_path=archive, expected_sha256=archive_sha)
        self.assertEqual(res["status"], "ready")
        self.assertTrue(res["recovered"])
        self.assertFalse(res["already_ready"])
        self.assertEqual(res["objects_verified"], 1)
        self.assertTrue((fresh_home / stock.READY_MARKER).is_file())

        # Second call is a fast idempotent no-op.
        res2 = stock.auto_recover(fresh_home, archive_path=archive, expected_sha256=archive_sha)
        self.assertEqual(res2["status"], "ready")
        self.assertTrue(res2["already_ready"])
        self.assertFalse(res2["recovered"])

        # Corrupt a pinned object file (mid-reset truncation) -> auto_recover quarantines and repairs it.
        corrupted_obj = fresh_home / stock.LOOM / stock._object_name(self.obj.name)
        corrupted_obj.write_bytes(b"corrupt")
        res3 = stock.auto_recover(fresh_home, archive_path=archive, expected_sha256=archive_sha)
        self.assertEqual(res3["status"], "ready")
        self.assertEqual(res3["quarantined"], 1)
        self.assertEqual(corrupted_obj.read_bytes(), b"sound")

    def test_auto_recover_rejects_unpinned_remote_and_unsafe_archive_members(self):
        import tarfile

        fresh_home = self.home.parent / "remote-home"
        with self.assertRaisesRegex(ValueError, "requires a pinned SHA-256"):
            stock.auto_recover(fresh_home, drive_id="1AbCdEfGhIjKlMnOpQrStUvWxYz")

        # Archive with path traversal member must be rejected cleanly.
        evil_archive = self.home.parent / "evil.tar"
        with tarfile.open(evil_archive, "w") as tf:
            info = tarfile.TarInfo(name="../escape.txt")
            data = b"nope"
            info.size = len(data)
            tf.addfile(info, io.BytesIO(data))
        with self.assertRaisesRegex(ValueError, "escapes staging"):
            stock.auto_recover(fresh_home, archive_path=evil_archive)

    def test_auto_recover_from_env_uses_drive_download_hook_with_sha256(self):
        import zipfile

        archive = self.home.parent / "stock-bundle.zip"
        with zipfile.ZipFile(archive, "w") as zf:
            for item in sorted(p for p in self.home.rglob("*") if p.is_file()):
                zf.write(item, arcname=item.relative_to(self.home).as_posix())
        archive_bytes = archive.read_bytes()
        archive_sha = hashlib.sha256(archive_bytes).hexdigest()

        fresh_home = self.home.parent / "colab-reset-home"

        def fake_download(dest, *, drive_id=None, url=None, timeout_s=600.0):
            self.assertEqual(drive_id, "1AbCdEfGhIjKlMnOpQrStUvWxYz")
            dest.write_bytes(archive_bytes)
            return "drive-http"

        env = {
            "MMC_STOCK_ASSETS_DRIVE_ID": "1AbCdEfGhIjKlMnOpQrStUvWxYz",
            "MMC_STOCK_ASSETS_SHA256": archive_sha,
        }
        with patch.object(stock, "_download_archive", side_effect=fake_download):
            res = stock.auto_recover_from_env(fresh_home, env=env)
        self.assertEqual(res["status"], "ready")
        self.assertEqual(res["source"], "drive-http")
        self.assertEqual(res["objects_verified"], 1)
        self.assertEqual(stock.verify(fresh_home)["objects_verified"], 1)

    def test_auto_recover_never_wipes_existing_cache_when_replacement_missing_or_invalid(self):
        import tarfile

        # Build one valid archive and one archive containing a corrupted inner object.
        valid_archive = self.home.parent / "valid.tar.gz"
        with tarfile.open(valid_archive, "w:gz") as tf:
            for item in sorted(p for p in self.home.rglob("*") if p.is_file()):
                tf.add(item, arcname=item.relative_to(self.home).as_posix())
        valid_sha = hashlib.sha256(valid_archive.read_bytes()).hexdigest()

        corrupt_src = self.home.parent / "corrupt-src"
        for item in sorted(p for p in self.home.rglob("*") if p.is_file()):
            dst = corrupt_src / item.relative_to(self.home)
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(b"bad!!" if item == self.obj else item.read_bytes())
        corrupt_archive = self.home.parent / "corrupt-inner.tar.gz"
        with tarfile.open(corrupt_archive, "w:gz") as tf:
            for item in sorted(p for p in corrupt_src.rglob("*") if p.is_file()):
                tf.add(item, arcname=item.relative_to(corrupt_src).as_posix())
        corrupt_sha = hashlib.sha256(corrupt_archive.read_bytes()).hexdigest()

        # Seed a worker cache that already has valid client/index and a corrupted object file.
        worker_home = self.home.parent / "preserve-cache-home"
        stock.auto_recover(worker_home, archive_path=valid_archive, expected_sha256=valid_sha)
        cached_client = worker_home / stock.LOOM / stock.CLIENT[0]
        cached_index = worker_home / stock.LOOM / stock.INDEX[0]
        cached_obj = worker_home / stock.LOOM / stock._object_name(self.obj.name)
        cached_obj.write_bytes(b"corrupt-existing")
        snapshot_before = {
            cached_client: cached_client.read_bytes(),
            cached_index: cached_index.read_bytes(),
            cached_obj: cached_obj.read_bytes(),
        }

        def assert_cache_untouched():
            for path, expected in snapshot_before.items():
                self.assertTrue(path.is_file(), f"existing cached file deleted: {path}")
                self.assertEqual(path.read_bytes(), expected, f"existing cached file mutated: {path}")

        # 1. No replacement source configured -> must leave existing cache completely untouched.
        res_none = stock.auto_recover(worker_home)
        self.assertEqual(res_none["status"], "incomplete")
        assert_cache_untouched()

        # 2. Missing replacement archive -> raises FileNotFoundError and leaves cache untouched.
        with self.assertRaises(FileNotFoundError):
            stock.auto_recover(worker_home, archive_path=self.home.parent / "does-not-exist.tar.gz")
        assert_cache_untouched()

        # 3. Wrong archive SHA-256 -> raises ValueError and leaves cache untouched.
        with self.assertRaisesRegex(ValueError, "SHA-256 checksum mismatch"):
            stock.auto_recover(worker_home, archive_path=valid_archive, expected_sha256="0" * 64)
        assert_cache_untouched()

        # 4. Archive matches outer SHA-256 but fails inner pinned SHA-1 verification -> leaves cache untouched.
        with self.assertRaisesRegex(ValueError, "failed pinned SHA-1 check"):
            stock.auto_recover(worker_home, archive_path=corrupt_archive, expected_sha256=corrupt_sha)
        assert_cache_untouched()

        # 5. Verified archive succeeds and atomically replaces the corrupted object.
        res_ok = stock.auto_recover(worker_home, archive_path=valid_archive, expected_sha256=valid_sha)
        self.assertEqual(res_ok["status"], "ready")
        self.assertEqual(res_ok["repaired"], 1)
        self.assertEqual(cached_obj.read_bytes(), b"sound")

    def _stock_archive(self, name, entries):
        """Make only local inert fixture archives, never a real Gradle cache."""
        import zipfile
        archive = self.home.parent / name
        with zipfile.ZipFile(archive, "w") as zf:
            for path, data in entries.items():
                zf.writestr(Path(path).as_posix(), data)
        return archive

    def _game_entries(self, *, objects=True):
        entries = {
            stock.LOOM / stock.INDEX[0]: (self.loom / stock.INDEX[0]).read_bytes(),
            stock.LOOM / stock.CLIENT[0]: (self.loom / stock.CLIENT[0]).read_bytes(),
        }
        if objects:
            entries[stock.LOOM / stock._object_name(self.obj.name)] = self.obj.read_bytes()
        return entries

    def test_auto_recover_does_not_install_archive_wrapper_payloads(self):
        entries = self._game_entries()
        marker = stock.DIST / "gradle-9.9.1-bin.zip.ok"
        launcher = stock.DIST / "gradle-9.9.1/lib/gradle-launcher-9.9.1.jar"
        extra = stock.DIST / "gradle-9.9.1/init.d/unrelated.txt"
        entries.update({marker: b"archive marker", launcher: b"inert archive bytes",
                        extra: b"unrelated archive bytes"})
        archive = self._stock_archive("wrapper-candidate.zip", entries)
        fresh = self.home.parent / "game-only"
        # The local archive needs no outer hash when every installed game
        # file is independently pin-verified. It can never provision code.
        report = stock.auto_recover(fresh, archive_path=archive)
        self.assertEqual(report["status"], "ready")
        self.assertFalse(report["wrapper_present"])
        self.assertFalse((fresh / stock.DIST).exists())
        self.assertEqual(stock.verify(fresh)["objects_verified"], 1)
        with self.assertRaisesRegex(ValueError, "wrapper is missing"):
            stock.verify_worker(fresh)

        # Even a separately hash-pinned archive may not change or add any
        # files to an independently provisioned wrapper.
        existing = self.home.parent / "separate-wrapper"
        for rel, data in ((marker, b"separate marker"), (launcher, b"separate launcher")):
            path = existing / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        report = stock.auto_recover(existing, archive_path=archive,
                                    expected_sha256=hashlib.sha256(archive.read_bytes()).hexdigest())
        self.assertEqual(report["status"], "ready")
        self.assertTrue(report["wrapper_present"])
        self.assertEqual((existing / marker).read_bytes(), b"separate marker")
        self.assertEqual((existing / launcher).read_bytes(), b"separate launcher")
        self.assertFalse((existing / extra).exists())
        self.assertEqual(stock.verify_worker(existing)["objects_verified"], 1)

    def test_archive_recovery_refuses_nested_checkout_in_any_planned_target(self):
        entries = self._game_entries()
        archive = self._stock_archive("all-game.zip", entries)
        for n, rel in enumerate(entries):
            with self.subTest(target=rel):
                fresh = self.home.parent / f"nested-target-{n}"
                marker = fresh / rel.parent / ".git"
                marker.parent.mkdir(parents=True)
                # No Git command or user repository: only a private inert
                # marker representing an unreviewed nested checkout.
                marker.write_bytes(b"nested marker")
                with self.assertRaisesRegex(ValueError, "nested Git checkout"):
                    stock.auto_recover(fresh, archive_path=archive)
                for target in entries:
                    self.assertFalse((fresh / target).exists())
                self.assertEqual(marker.read_bytes(), b"nested marker")
                self.assertFalse((fresh / stock.READY_MARKER).exists())

        # A nested checkout outside all actual targets remains untouched.
        fresh = self.home.parent / "unrelated-nested"
        prefix = "00" if self.obj.name[:2] != "00" else "ff"
        marker = fresh / stock.LOOM / "assets/objects" / prefix / ".git"
        marker.parent.mkdir(parents=True)
        marker.write_bytes(b"unrelated marker")
        self.assertEqual(stock.auto_recover(fresh, archive_path=archive)["status"], "ready")
        self.assertEqual(marker.read_bytes(), b"unrelated marker")

    def test_archive_extraction_refuses_git_markers_in_private_staging(self):
        for n, path in enumerate(("nested/.git/config", "nested/.GIT/config", "nested/.git./config")):
            with self.subTest(path=path):
                entries = self._game_entries()
                entries[path] = b"inert marker"
                archive = self._stock_archive(f"nested-member-{n}.zip", entries)
                fresh = self.home.parent / f"nested-member-home-{n}"
                with self.assertRaisesRegex(ValueError, "Git checkout marker"):
                    stock.auto_recover(fresh, archive_path=archive)
                self.assertFalse((fresh / stock.LOOM).exists())

    def test_mixed_archive_refuses_bad_part_before_any_direct_replacement(self):
        entries = self._game_entries(objects=False)
        part = stock._part_name(self.obj.name[:2])
        entries[part] = b"wrong"
        archive = self._stock_archive("bad-mixed.zip", entries)
        fresh = self.home.parent / "bad-mixed-home"
        client = fresh / stock.LOOM / stock.CLIENT[0]
        client.parent.mkdir(parents=True)
        client.write_bytes(b"prior damaged client")
        with self.assertRaisesRegex(ValueError, "part SHA-1 mismatch"):
            stock.auto_recover(fresh, archive_path=archive)
        self.assertEqual(client.read_bytes(), b"prior damaged client")
        self.assertFalse((fresh / stock.LOOM / stock.INDEX[0]).exists())
        self.assertFalse((fresh / stock.LOOM / stock._object_name(self.obj.name)).exists())
        self.assertFalse((fresh / stock.READY_MARKER).exists())

        # Without a prospective pinned client, no partial direct write
        # from this mixed source can precede admission of its parts.
        entries.pop(stock.LOOM / stock.CLIENT[0])
        entries[part] = self.obj.read_bytes()
        archive = self._stock_archive("missing-pin-mixed.zip", entries)
        fresh = self.home.parent / "missing-pin-mixed-home"
        with self.assertRaisesRegex(ValueError, "prospective pinned index and client"):
            stock.auto_recover(fresh, archive_path=archive)
        self.assertFalse((fresh / stock.LOOM).exists())

    def test_mixed_archive_uses_prospective_pins_and_skips_unneeded_direct_part(self):
        entries = self._game_entries(objects=False)
        part = stock._part_name(self.obj.name[:2])
        entries[part] = self.obj.read_bytes()
        archive = self._stock_archive("valid-mixed.zip", entries)
        fresh = self.home.parent / "valid-mixed-home"
        report = stock.auto_recover(fresh, archive_path=archive)
        self.assertEqual(report["status"], "ready")
        self.assertEqual(report["installed"], 3)

        # An object already scheduled for a direct pin-verified swap
        # does not require or get installed again from its supplied part.
        entries = self._game_entries()
        entries[part] = b"wrong"
        archive = self._stock_archive("direct-with-unused-part.zip", entries)
        fresh = self.home.parent / "direct-with-unused-part-home"
        report = stock.auto_recover(fresh, archive_path=archive)
        self.assertEqual(report["status"], "ready")
        self.assertEqual(report["installed"], 3)

    def test_mixed_archive_retains_verified_partial_parts_and_checks_actual_targets(self):
        # Choose a second, distinct tiny indexed object so a valid available
        # part can be retained when another prefix has not yet been supplied.
        original = self.obj.read_bytes()
        second = b"second inert fixture"
        digest = hashlib.sha1(second).hexdigest()
        self.assertNotEqual(digest[:2], self.obj.name[:2])
        index = json.dumps({"objects": {
            "first": {"hash": self.obj.name, "size": len(original)},
            "second": {"hash": digest, "size": len(second)},
        }}).encode()
        with patch.object(stock, "INDEX", (stock.INDEX[0], len(index), hashlib.sha1(index).hexdigest())):
            entries = self._game_entries(objects=False)
            entries[stock.LOOM / stock.INDEX[0]] = index
            entries[stock._part_name(self.obj.name[:2])] = original
            archive = self._stock_archive("partial-mixed.zip", entries)
            fresh = self.home.parent / "partial-mixed-home"
            report = stock.auto_recover(fresh, archive_path=archive)
            self.assertEqual(report["status"], "incomplete")
            self.assertEqual(report["required_parts"], [digest[:2]])
            self.assertEqual(report["installed"], 3)
            self.assertEqual((fresh / stock.LOOM / stock._object_name(self.obj.name)).read_bytes(), original)
            self.assertFalse((fresh / stock.LOOM / stock._object_name(digest)).exists())

            # A later verified private part resumes without rewriting the
            # already installed bytes or requiring direct files again.
            parts = self.home.parent / "remaining-parts"
            parts.mkdir()
            (parts / stock._part_name(digest[:2])).write_bytes(second)
            report = stock.auto_recover(fresh, parts_dir=parts)
            self.assertEqual(report["status"], "ready")
            self.assertEqual(report["installed"], 1)
            self.assertEqual((fresh / stock.LOOM / stock._object_name(digest)).read_bytes(), second)

            # A part-only object's actual nested checkout must block even the
            # first direct file from this same mixed archive being published.
            fresh = self.home.parent / "nested-part-home"
            marker = fresh / stock.LOOM / Path(stock._object_name(self.obj.name)).parent / ".git"
            marker.parent.mkdir(parents=True)
            marker.write_bytes(b"part target marker")
            with self.assertRaisesRegex(ValueError, "nested Git checkout"):
                stock.auto_recover(fresh, archive_path=archive)
            self.assertFalse((fresh / stock.LOOM / stock.CLIENT[0]).exists())
            self.assertFalse((fresh / stock.LOOM / stock.INDEX[0]).exists())
            self.assertFalse((fresh / stock.LOOM / stock._object_name(self.obj.name)).exists())
            self.assertEqual(marker.read_bytes(), b"part target marker")

    def test_auto_recover_lock_and_stage_are_inside_an_ignored_home(self):
        self._isolated_git(self._exercise_private_recovery_root)

    def _exercise_private_recovery_root(self, root):
        archive = self._stock_archive("private-root-game.zip", self._game_entries())
        checkout = root / "recovery-checkout"
        subprocess.run(["git", "init", "-q", str(checkout)], check=True)
        (checkout / ".gitignore").write_text("/worker/\n/explicit-lock/\n", encoding="utf-8")
        fresh = checkout / "worker"
        report = stock.auto_recover(fresh, archive_path=archive)
        self.assertEqual(report["status"], "ready")
        self.assertTrue((fresh / stock._RECOVERY_LOCK).is_file())
        self.assertFalse((checkout / stock._RECOVERY_LOCK).exists())
        self.assertFalse(list(checkout.glob(".stock-stage-*")))
        self.assertFalse(list(fresh.glob(".stock-stage-*")))

        # A reviewed explicit private lock directory remains supported.
        # Once the worker's pinned object needs repair, this lock is actually
        # acquired; the existing per-home marker is not replaced or moved.
        (fresh / stock.LOOM / stock._object_name(self.obj.name)).unlink()
        explicit = checkout / "explicit-lock"
        report = stock.auto_recover(fresh, archive_path=archive, lock_dir=explicit)
        self.assertEqual(report["status"], "ready")
        self.assertTrue((explicit / stock._RECOVERY_LOCK).is_file())
        self.assertFalse((checkout / stock._RECOVERY_LOCK).exists())
        self.assertTrue((fresh / stock._RECOVERY_LOCK).is_file())
        self.assertFalse(list(checkout.glob(".stock-stage-*")))

        # The checkout root itself is not private even though worker/ is.
        (fresh / stock.LOOM / stock._object_name(self.obj.name)).unlink()
        with self.assertRaisesRegex(ValueError, "ignored storage"):
            stock.auto_recover(fresh, archive_path=archive, lock_dir=checkout)
        self.assertFalse((checkout / stock._RECOVERY_LOCK).exists())
        self.assertFalse((fresh / stock.LOOM / stock._object_name(self.obj.name)).exists())

    def test_auto_recover_refuses_linked_explicit_lock_without_writing(self):
        archive = self._stock_archive("linked-lock-game.zip", self._game_entries())
        target = self.home.parent / "lock-target"
        target.mkdir()
        linked = self.home.parent / "linked-lock"
        try:
            linked.symlink_to(target, target_is_directory=True)
        except OSError as exc:
            self.skipTest(str(exc))
        fresh = self.home.parent / "linked-lock-worker"
        with self.assertRaisesRegex(ValueError, "linked or indirect"):
            stock.auto_recover(fresh, archive_path=archive, lock_dir=linked)
        self.assertFalse((target / stock._RECOVERY_LOCK).exists())
        self.assertFalse((fresh / stock.LOOM).exists())



@unittest.skipUnless(sys.platform == "linux" and platform.machine() in ("x86_64", "amd64"),
                     "reviewed runtime cache is Linux x86-64 only")
class StockRuntimeArchive(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.home, self.mirror = self.root / "source", self.root / "mirror"
        self.home.mkdir(mode=0o700)
        self.mirror.mkdir(mode=0o700)
        artifact = b"reviewed fake Java code"
        path = ("caches/modules-2/files-2.1/example.group/example-module/1.0/"
                + hashlib.sha1(artifact).hexdigest() + "/example-module-1.0.jar")
        self.payloads = {
            path: artifact,
            **{name: b"fake repository resolution metadata " + name.encode()
               for name in stock._RUNTIME_INDEXES},
            "caches/modules-2/metadata-2.107/descriptors/example.group/example-module/1.0/"
            + "a" * 32 + "/descriptor.bin": b"fake descriptor",
        }
        self.pf_paths = {name: b"fake original PF " + name.encode() for name in stock._RUNTIME_PF_EMI}
        self.loom_paths = {name: b"fake original Loom release " + name.encode() for name in stock._RUNTIME_LOOM}
        self.payloads.update(self.pf_paths)
        self.payloads.update(self.loom_paths)
        self.enterContext(patch.object(stock, "_RUNTIME_PF_EMI", {
            name: (len(data), hashlib.sha256(data).hexdigest()) for name, data in self.pf_paths.items()
        }))
        self.enterContext(patch.object(stock, "_RUNTIME_LOOM", {
            name: (len(data), hashlib.sha256(data).hexdigest(), hashlib.sha1(data).hexdigest())
            for name, data in self.loom_paths.items()
        }))
        for name, data in self.payloads.items():
            target = (self.mirror / name.removeprefix(stock._RUNTIME_PREFIX)
                      if name.startswith(stock._RUNTIME_PREFIX) else self.home / name)
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        # The official cache-copy contract omits these transient files, not
        # arbitrary project inputs or binary repository-resolution metadata.
        (self.home / "caches/modules-2/modules-2.lock").write_bytes(b"do not copy")
        (self.home / "caches/modules-2/gc.properties").write_bytes(b"do not copy")
        self.manifest = self.root / "approved-manifest.json"
        self.manifest.write_bytes(self.manifest_bytes())
        self.manifest_pin = stock._file_sha256(self.manifest)
        self.output = self.root / stock.RUNTIME_ARCHIVE_NAME
        self.enterContext(patch.multiple(stock, _RUNTIME_PROOF_MANIFEST_SHA=self.manifest_pin,
            _RUNTIME_PROOF_MANIFEST_BYTES=self.manifest.stat().st_size,
            _RUNTIME_PROOF_CACHE_ROWS=len(self.payloads),
            _RUNTIME_PROOF_CACHE_BYTES=sum(len(data) for data in self.payloads.values())))

    def restore(self, home, **kwargs):
        kwargs.setdefault("expected_manifest_sha256", self.manifest_pin)
        return stock.restore_runtime_archive(home, **kwargs)

    def ready_marker(self, report, *, volume_id="vo-fake"):
        remote, digest = stock.RUNTIME_ARCHIVE_NAME, report["archive_sha256"]
        side = (digest + "  " + remote + "\n").encode("ascii")
        members = stock._RUNTIME_PROOF_MEMBERS
        return {"schema": 1, "status": "VERIFIED_PORTABLE_OFFLINE_STOCK_RUNTIME_READY",
                "runtime_ready": True, "canonical_full_remote_readback": True,
                "force": False, "stock_gameplay_qualified": False, "private_volume_id": volume_id,
                "canonical_archive": remote, "archive_bytes": report["archive_bytes"], "archive_sha256": digest,
                "manifest_sha256": self.manifest_pin, "manifest_rows": len(self.payloads),
                "manifest_bytes": self.manifest.stat().st_size, "manifest_content_bytes": sum(map(len, self.payloads.values())),
                "sidecar_bytes": len(side), "sidecar_sha256": hashlib.sha256(side).hexdigest(),
                **{key: stock._RUNTIME_CONTEXT[key] for key in ("minecraft", "gradle", "jdk", "platform")},
                "direct_upstream_rows_exact": stock._RUNTIME_PROOF_UPSTREAM_ROWS,
                "companion_sha256": stock._RUNTIME_PROOF_COMPANION[1], "actual_assets_verified_per_home": 5404,
                "original_asset_index_sha1": stock.INDEX[2],
                "original_version_info_sha256": stock._RUNTIME_LOOM["caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"][1],
                "source_head": stock._RUNTIME_PROOF_SOURCE_HEAD, "source_manifest_sha256": stock._RUNTIME_PROOF_SOURCE_MANIFEST_SHA,
                "a6_terminal_sha256": stock._RUNTIME_PROOF_TERMINAL_SHA,
                "a6_external_readback_sha256": stock._RUNTIME_PROOF_EXTERNAL_SHA,
                "generated_dependency_rule": {"name": stock._RUNTIME_PROOF_GENERATED, "raw_bytes": stock._RUNTIME_PROOF_GENERATED_SIZE,
                    "canonical_member_manifest_sha256": members["manifest_sha256"], "canonical_member_manifest_bytes": members["manifest_bytes"],
                    "members": members["members"], "files": members["file_members"], "expanded_bytes": members["expanded_bytes"],
                    "actual_raw_sha256": list(stock._RUNTIME_PROOF_RAW_GENERATED), "historical_a5_raw_equivalence_claimed": False},
                "two_actual_home_proofs": [{"home": f"fresh-{i+1}", "assets_verified": 5404,
                    "upstream_exact_count": stock._RUNTIME_PROOF_UPSTREAM_ROWS, "companion_exact": True,
                    "testkit_classes": stock._RUNTIME_PROOF_TESTKIT, "manifest": {"bytes": members["manifest_bytes"], "sha256": members["manifest_sha256"]},
                    "members": members["members"], "file_members": members["file_members"], "expanded_bytes": members["expanded_bytes"],
                    "raw_generated_sha256": stock._RUNTIME_PROOF_RAW_GENERATED[i]} for i in range(2)]}

    def manifest_bytes(self, *, payloads=None, **updates):
        values = self.payloads if payloads is None else payloads
        data = dict(stock._RUNTIME_CONTEXT, files=[
            {"path": name, "size": len(value), "sha256": hashlib.sha256(value).hexdigest()}
            for name, value in sorted(values.items())
        ])
        data.update(updates)
        return json.dumps(data, sort_keys=True).encode()

    def make_archive(self, path, *, raw=None, extra=(), changed=None):
        raw = self.manifest_bytes() if raw is None else raw
        payloads = dict(self.payloads)
        payloads.update(changed or {})
        with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as tf:
            for name, data in [(stock._RUNTIME_MANIFEST, raw), *sorted(payloads.items())]:
                info = tarfile.TarInfo(name)
                info.size = len(data)
                tf.addfile(info, io.BytesIO(data))
            for entry, data in extra:
                tf.addfile(entry, io.BytesIO(data) if data is not None else None)
        return stock._file_sha256(path)

    def stage(self):
        return stock.stage_runtime_archive(
            self.home, self.mirror, self.manifest,
            stock._file_sha256(self.manifest), self.output)

    def test_reviewed_runtime_archive_roundtrip_no_overwrite_and_no_asset_claim(self):
        report = self.stage()
        self.assertEqual(report["files_verified"], len(self.payloads))
        self.assertFalse(report["offline_verified"])
        with tarfile.open(self.output, "r:") as tf:
            self.assertEqual(tf.getnames(), [stock._RUNTIME_MANIFEST, *sorted(self.payloads)])
        with self.assertRaisesRegex(ValueError, "new separate"):
            self.stage()

        fresh = self.root / "fresh"
        fresh.mkdir(mode=0o700)
        game = fresh / stock.LOOM / "assets/objects/existing"
        game.parent.mkdir(parents=True)
        game.write_bytes(b"old independently verified asset witness")
        with patch.object(stock, "_download_from_modal_volume") as download:
            restored = self.restore(
                fresh, archive_path=self.output, expected_sha256=report["archive_sha256"])
            self.assertEqual(restored["files_installed"], len(self.payloads))
            self.assertEqual(restored["manifest_sha256"], self.manifest_pin)
            marker = Path(restored["manifest_path"])
            self.assertEqual(marker, fresh / stock._RUNTIME_RESTORED_MANIFEST)
            self.assertEqual(marker.read_bytes(), self.manifest.read_bytes())
            self.assertEqual(marker.stat().st_nlink, 1)
            self.assertEqual(marker.stat().st_mode & 0o777, 0o600)
            self.assertFalse(restored["remote_ready_receipt_verified"])
            self.assertEqual(restored["pf_emi_mirror"], str(fresh / stock._RUNTIME_PREFIX))
            original = "caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"
            self.assertEqual(restored["original_minecraft_metadata_path"], str(fresh / original))
            self.assertEqual(restored["original_minecraft_metadata_sha256"],
                             hashlib.sha256(self.payloads[original]).hexdigest())
            self.assertFalse(restored["offline_verified"])
            self.assertEqual(game.read_bytes(), b"old independently verified asset witness")
            for name, data in self.payloads.items():
                self.assertEqual((fresh / name).read_bytes(), data)
                self.assertEqual((fresh / name).stat().st_nlink, 1)
                self.assertEqual((fresh / name).stat().st_mode & 0o777, 0o600)
            again = self.restore(
                fresh, archive_path=self.output, expected_sha256=report["archive_sha256"])
            self.assertEqual(again["files_installed"], 0)
            download.assert_not_called()
        refused = self.root / "wrong-manifest-pin"
        with self.assertRaisesRegex(ValueError, "separate reviewed pin"):
            self.restore(refused, archive_path=self.output, expected_sha256=report["archive_sha256"], expected_manifest_sha256="a" * 64)
        self.assertFalse((refused / "caches").exists())
        self.assertFalse((refused / stock._RUNTIME_RESTORED_MANIFEST).exists())
        collision = self.root / "existing-manifest"
        collision.mkdir(mode=0o700)
        old_marker = collision / stock._RUNTIME_RESTORED_MANIFEST
        old_marker.write_bytes(b"old unrelated manifest")
        with self.assertRaisesRegex(ValueError, "manifest conflicts"):
            self.restore(collision, archive_path=self.output, expected_sha256=report["archive_sha256"])
        self.assertEqual(old_marker.read_bytes(), b"old unrelated manifest")
        self.assertFalse((collision / "caches").exists())

        conflict = next(name for name in self.payloads if name.startswith("caches/modules-2/files-2.1/"))
        (fresh / conflict).write_bytes(b"do not overwrite this changed file")
        missing = next(iter(self.loom_paths))
        (fresh / missing).unlink()
        with self.assertRaisesRegex(ValueError, "conflicts"):
            self.restore(fresh, archive_path=self.output,
                                          expected_sha256=report["archive_sha256"])
        self.assertEqual((fresh / conflict).read_bytes(), b"do not overwrite this changed file")
        self.assertFalse((fresh / missing).exists())

    def test_runtime_restore_refuses_existing_mutable_metadata_without_touching_it(self):
        report = self.stage()
        dest = self.root / "stale-home"
        dest.mkdir(mode=0o700)
        stale = dest / "caches/fabric-loom/26.4.1/mojang_minecraft_info.json"
        stale.parent.mkdir(parents=True)
        stale.write_bytes(b"unreviewed mutable version metadata")
        with self.assertRaisesRegex(ValueError, "fresh home without mutable Minecraft"):
            self.restore(dest, archive_path=self.output, expected_sha256=report["archive_sha256"])
        self.assertEqual(stale.read_bytes(), b"unreviewed mutable version metadata")
        self.assertFalse((dest / "caches/modules-2").exists())

    def test_runtime_archive_rejects_unreviewed_paths_context_members_links_and_tail(self):
        target = self.root / "input.tar"
        example = next(name for name in self.payloads if name.startswith("caches/modules-2/files-2.1/"))
        forbidden = {**self.payloads, "caches/modules-2/files-2.1/g/m/v/" + "a" * 40
                     + "/music.ogg": b"not permitted"}
        duplicated = json.loads(self.manifest_bytes())
        duplicated["files"].append(duplicated["files"][0])
        wrong_pf = dict(self.payloads)
        pf = next(iter(self.pf_paths))
        wrong_pf[pf] = b"not the separately pinned PF file"
        original = "caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"
        self.assertIn(original, stock._RUNTIME_LOOM)
        fabric_api = "caches/fabric-loom/fabric-api/fabric-api-0.170.0+26.4.1.pom"
        self.assertIn(fabric_api, stock._RUNTIME_LOOM)
        invalid_manifests = [
            self.manifest_bytes(payloads={k: v for k, v in self.payloads.items() if k != fabric_api}),
            self.manifest_bytes(payloads={**self.payloads, fabric_api: b"changed direct Maven metadata"}),
            self.manifest_bytes(payloads={**self.payloads, "caches/fabric-loom/fabric-api/fabric-api-deprecated-0.170.0+26.4.1.pom": b"unreviewed"}),
            self.manifest_bytes(payloads={**self.payloads, "caches/fabric-loom/mojang_versions_manifest.json": b"mutable"}),
            self.manifest_bytes(payloads={**self.payloads, "caches/fabric-loom/26.4.1/mojang_minecraft_info.json": b"mutable"}),
            self.manifest_bytes(payloads={k: v for k, v in self.payloads.items() if k != original}),
            self.manifest_bytes(gradle="9.9.0"),
            json.dumps(duplicated).encode(),
            self.manifest_bytes(payloads=wrong_pf),
            self.manifest_bytes(payloads=forbidden),
            self.manifest_bytes(payloads={**self.payloads, "gradle.properties": b"not permitted"}),
            self.manifest_bytes(payloads={**self.payloads, "../secret": b"not permitted"}),
            self.manifest_bytes().replace(b'"schema": 1', b'"schema": 1, "schema": 1'),
        ]
        for index, raw in enumerate(invalid_manifests):
            with self.subTest(manifest=index):
                sha = self.make_archive(target, raw=raw)
                fresh = self.root / f"bad-manifest-{index}"
                with self.assertRaises(ValueError):
                    self.restore(fresh, archive_path=target, expected_sha256=sha,
                                 expected_manifest_sha256=hashlib.sha256(raw).hexdigest())
                self.assertFalse((fresh / "caches").exists())

        duplicate = tarfile.TarInfo(example)
        duplicate.size = len(self.payloads[example])
        # USTAR linkname has a 100-byte field (unlike the split member path).
        # Link to a real short reviewed member so both archive records reach
        # the production rejection instead of failing during fixture creation.
        self.assertIn(original, self.payloads)
        self.assertLessEqual(len(original.encode("ascii")), 100)
        link = tarfile.TarInfo("extra-link")
        link.type, link.linkname = tarfile.SYMTYPE, original
        hardlink = tarfile.TarInfo("extra-hardlink")
        hardlink.type, hardlink.linkname = tarfile.LNKTYPE, original
        for index, (entry, data) in enumerate(((duplicate, self.payloads[example]), (link, None), (hardlink, None))):
            with self.subTest(member=entry.name):
                sha = self.make_archive(target, extra=[(entry, data)])
                fresh = self.root / f"bad-member-{index}"
                with self.assertRaises(ValueError):
                    self.restore(fresh, archive_path=target, expected_sha256=sha)
                self.assertFalse((fresh / "caches").exists())
        sha = self.make_archive(target, changed={example: b"x" * len(self.payloads[example])})
        with self.assertRaisesRegex(ValueError, "changed runtime archive member"):
            self.restore(self.root / "bad-size", archive_path=target, expected_sha256=sha)
        self.make_archive(target)
        # A valid historical/GNU regular header is not the promised USTAR
        # format, even if tarfile agrees on member names, offsets and bytes.
        raw = self.manifest_bytes()
        with tarfile.open(target, "w", format=tarfile.GNU_FORMAT) as tf:
            for name, data in [(stock._RUNTIME_MANIFEST, raw), *sorted(self.payloads.items())]:
                info = tarfile.TarInfo(name)
                info.size = len(data)
                tf.addfile(info, io.BytesIO(data))
        with self.assertRaisesRegex(ValueError, "not standard USTAR"):
            self.restore(self.root / "bad-header", archive_path=target,
                                          expected_sha256=stock._file_sha256(target))
        self.make_archive(target)
        with tarfile.open(target, "r:") as tf:
            member = next(m for m in tf if m.size % 512)
        with target.open("r+b") as stream:
            stream.seek(member.offset_data + member.size)
            stream.write(b"X")
        with self.assertRaisesRegex(ValueError, "alignment padding"):
            self.restore(self.root / "bad-padding", archive_path=target,
                                          expected_sha256=stock._file_sha256(target))
        self.assertFalse((self.root / "bad-header/caches").exists())
        self.assertFalse((self.root / "bad-padding/caches").exists())
        self.make_archive(target)
        with target.open("ab") as stream:
            stream.write(b"hidden trailing data")
        with self.assertRaisesRegex(ValueError, "trailing"):
            self.restore(self.root / "bad-tail", archive_path=target,
                                          expected_sha256=stock._file_sha256(target))
        with self.assertRaises(ValueError):
            self.restore(self.root / "bad-pin", archive_path=target,
                                          expected_sha256="0" * 64)

        # Extra source cache entries and exclusive source hardlinks are refused
        # before an output archive is published.
        extra = self.home / "caches/modules-2/extra"
        extra.write_bytes(b"not reviewed")
        with self.assertRaisesRegex(ValueError, "unexpected runtime cache file"):
            self.stage()
        self.assertFalse(self.output.exists())
        extra.unlink()
        alias = self.root / "alias"
        os.link(self.home / example, alias)
        with self.assertRaisesRegex(ValueError, "link or non-regular"):
            self.stage()
        self.assertFalse(self.output.exists())
        alias.unlink()
        # An extra destination file is never overwritten or silently accepted.
        valid = self.stage()
        broad = self.root / "broad-runtime"
        broad.mkdir(mode=0o700)
        broad.chmod(0o755)
        with self.assertRaisesRegex(ValueError, "owned private"):
            self.restore(broad, archive_path=self.output, expected_sha256=valid["archive_sha256"])
        self.assertEqual(broad.stat().st_mode & 0o777, 0o755)
        self.assertEqual(list(broad.iterdir()), [])
        dest_root = self.root / "extra-destination"
        dest_root.mkdir(mode=0o700)
        unexpected = dest_root / "caches/modules-2/extra"
        unexpected.parent.mkdir(parents=True)
        unexpected.write_bytes(b"preserve")
        with self.assertRaisesRegex(ValueError, "unexpected runtime cache file"):
            self.restore(self.root / "extra-destination", archive_path=self.output,
                                          expected_sha256=valid["archive_sha256"])
        self.assertEqual(unexpected.read_bytes(), b"preserve")
        self.assertFalse((self.root / "extra-destination" / next(iter(self.loom_paths))).exists())

    def test_runtime_archive_explicit_modal_pin_profile_workspace_separate_path_and_no_ambient_token(self):
        report = self.stage()
        sha = report["archive_sha256"]
        n = report["archive_bytes"]
        fresh = self.root / "remote"
        with (patch.dict(os.environ, {}, clear=True),
              patch.object(stock, "_download_from_modal_volume") as legacy,
              patch.object(stock.subprocess, "run") as transfer):
            ready = json.dumps(self.ready_marker(report), sort_keys=True).encode()
            ready_pin = hashlib.sha256(ready).hexdigest()
            remote = {"expected_sha256": sha, "expected_bytes": n, "modal_volume": "volume",
                      "modal_profile": "acct1", "modal_workspace": "expected",
                      "modal_remote_path": stock.RUNTIME_ARCHIVE_NAME, "expected_manifest_sha256": self.manifest_pin,
                      "expected_ready_bytes": len(ready), "expected_ready_sha256": ready_pin}
            for delta in ({"expected_sha256": ""}, {"expected_bytes": None}, {"expected_bytes": 0},
                          {"expected_manifest_sha256": None}, {"expected_manifest_sha256": "a"*64},
                          {"expected_ready_bytes": None}, {"expected_ready_sha256": None},
                          {"modal_profile": None}, {"modal_workspace": None},
                          {"modal_remote_path": stock.DEFAULT_MODAL_STOCK_REMOTE_PATH}):
                with self.assertRaises(ValueError):
                    self.restore(fresh, **{**remote, **delta})
            with patch.dict(os.environ, {"MODAL_TOKEN_ID": "never-print-fake-token"}):
                with self.assertRaisesRegex(ValueError, "clear ambient MODAL_TOKEN_ID"):
                    self.restore(fresh, **remote)
            transfer.assert_not_called()
            legacy.assert_not_called()
            transfer.return_value = subprocess.CompletedProcess([], 3, stdout=b"", stderr=b"not for logs")
            with self.assertRaisesRegex(RuntimeError, "explicit identity and exact named pair"):
                self.restore(fresh, **remote)
            legacy.assert_not_called()
            transfer.reset_mock()

            def mock_get(argv, **kwargs):
                dest, volume, workspace, path, size, digest, manifest_sha, ready_size, ready_sha = json.loads(argv[-1])
                self.assertEqual((volume, workspace, path, size, digest, manifest_sha, ready_size, ready_sha),
                                 ("volume", "expected", stock.RUNTIME_ARCHIVE_NAME, n, sha, self.manifest_pin, len(ready), ready_pin))
                self.assertEqual(kwargs["env"]["MODAL_PROFILE"], "acct1")
                self.assertNotIn("MODAL_TOKEN_ID", kwargs["env"])
                self.assertIn("_runtime_modal_archive_child", argv[-3])
                Path(dest).write_bytes(self.output.read_bytes())
                return subprocess.CompletedProcess([], 0, stdout=json.dumps(
                    {"identity_verified": True, "bytes": n, "sha256": sha, "manifest_sha256": self.manifest_pin,
                     "ready_receipt_sha256": ready_pin, "ready_receipt_verified": True}).encode(), stderr=b"")
            transfer.side_effect = mock_get
            restored = self.restore(fresh, **remote)
            self.assertEqual(restored["files_installed"], len(self.payloads))
            self.assertFalse(restored["offline_verified"])
            self.assertTrue(restored["remote_ready_receipt_verified"])
            self.assertTrue(restored["remote_named_pair_readback_verified"])
            self.assertEqual(restored["remote_ready_receipt_sha256"], ready_pin)
            transfer.assert_called_once()
            legacy.assert_not_called()

    def test_runtime_modal_child_requires_exact_pair_and_verified_sidecar(self):
        report = self.stage()
        sha = report["archive_sha256"]
        n = report["archive_bytes"]
        remote = stock.RUNTIME_ARCHIVE_NAME
        volume = StockCodeInputTests.FakeVolume(StockCodeInputTests.Missing)
        volume.object_id = "vo-fake"
        ready = json.dumps(self.ready_marker(report), sort_keys=True).encode()
        ready_pin = hashlib.sha256(ready).hexdigest()
        args = ("volume", "expected", remote, n, sha, self.manifest_pin, len(ready), ready_pin)
        root = self.root / "remote-stage"
        root.mkdir(mode=0o700)
        destination = root / "runtime.tar"
        with patch.object(stock, "_stock_modal_volume", return_value=(volume, StockCodeInputTests.Missing)):
            volume.files["/" + remote] = self.output.read_bytes()
            with self.assertRaisesRegex(ValueError, "archive and sidecar"):
                stock._runtime_modal_archive_child(destination, *args)
            self.assertFalse(destination.exists())
            volume.files["/" + remote + ".sha256"] = (sha + "  " + remote + "\n").encode()
            with self.assertRaisesRegex(ValueError, "canonical runtime READY receipt"):
                stock._runtime_modal_archive_child(destination, *args)
            self.assertFalse(destination.exists())
            for nbad, changes in enumerate(({"runtime_ready": False}, {"private_volume_id": "vo-other"},
                                            {"manifest_sha256": "a" * 64}, {"canonical_full_remote_readback": False})):
                bad = json.dumps({**self.ready_marker(report), **changes}, sort_keys=True).encode()
                volume.files["/" + remote + ".ready.json"] = bad
                bad_root = self.root / f"bad-ready-{nbad}"
                bad_root.mkdir(mode=0o700)
                with self.assertRaisesRegex(ValueError, "READY receipt"):
                    stock._runtime_modal_archive_child(bad_root / "runtime.tar", *args[:6], len(bad), hashlib.sha256(bad).hexdigest())
                self.assertFalse((bad_root / "runtime.tar").exists())
            volume.files["/" + remote + ".ready.json"] = ready
            # A present but wrong exact-length sidecar must fail before any
            # runtime cache is published just as an absent sidecar does.
            side = (sha + "  " + remote + "\n").encode()
            remote_side = "/" + remote + ".sha256"
            wrong_digest = (("0" if sha[0] != "0" else "1") + sha[1:] + "  " + remote + "\n").encode()
            wrong_filename = (sha + "  " + ("x" if remote[0] != "x" else "y") + remote[1:] + "\n").encode()
            for idx, bad in enumerate((wrong_digest, wrong_filename)):
                self.assertEqual(len(bad), len(side))
                volume.files[remote_side] = bad
                fresh = self.root / f"wrong-runtime-sidecar-{idx}"
                def fake_download(dest, *, volume, profile, workspace, remote_path, size, digest, manifest_sha256, ready_size, ready_digest, timeout_s):
                    self.assertEqual((volume, profile, workspace, remote_path, size, digest, manifest_sha256, ready_size, ready_digest),
                                     ("volume", "acct1", "expected", remote, n, sha, self.manifest_pin, len(ready), ready_pin))
                    return stock._runtime_modal_archive_child(dest, volume, workspace, remote_path, size, digest,
                                                             manifest_sha256, ready_size, ready_digest)
                with patch.object(stock, "_download_runtime_modal_archive", side_effect=fake_download):
                    with self.assertRaisesRegex(ValueError, "remote readback or staged copy mismatch"):
                        self.restore(fresh, expected_sha256=sha, expected_bytes=n,
                                     modal_volume="volume", modal_profile="acct1",
                                     modal_workspace="expected", modal_remote_path=remote,
                                     expected_ready_bytes=len(ready), expected_ready_sha256=ready_pin)
                self.assertFalse((fresh / "caches").exists())
            volume.files[remote_side] = side
            r = stock._runtime_modal_archive_child(destination, *args)
            self.assertEqual(r, {"identity_verified": True, "bytes": n, "sha256": sha,
                                 "manifest_sha256": self.manifest_pin, "ready_receipt_sha256": ready_pin,
                                 "ready_receipt_verified": True})
            self.assertEqual(destination.read_bytes(), self.output.read_bytes())
            self.assertEqual(volume.calls[-2:], [("read", "/" + remote), ("read", "/" + remote + ".sha256")])
    def test_runtime_staging_cli_requires_separate_reviewed_inputs_and_never_uploads(self):
        argv = ["stock-inputs", "--gradle-home", str(self.home),
                "--stage-runtime-archive", str(self.output),
                "--runtime-manifest", str(self.manifest),
                "--runtime-manifest-sha256", stock._file_sha256(self.manifest),
                "--runtime-pf-emi-mirror", str(self.mirror)]
        with (patch.object(stock, "verify_worker", return_value={"missing": 0, "changed": 0, "objects_verified": 2}) as game,
              patch.object(stock, "_download_from_modal_volume") as download,
              patch.object(stock, "backup_to_modal_volume") as upload,
              redirect_stdout(io.StringIO())):
            self.assertEqual(mmc_port.main(argv), 0)
            game.assert_called_once_with(self.home)
            self.assertTrue(self.output.is_file())
            download.assert_not_called()
            upload.assert_not_called()


    def test_generated_runtime_members_compare_only_complete_supported_jar_payload(self):
        import stat
        import warnings
        first, second, changed = (self.root / name for name in ("one.jar", "two.jar", "changed.jar"))
        def build(path, rows, year):
            with zipfile.ZipFile(path, "w") as jar:
                for name, payload in rows:
                    info = zipfile.ZipInfo(name, date_time=(year, 1, 1, 0, 0, 0))
                    info.compress_type = zipfile.ZIP_STORED
                    jar.writestr(info, payload)
        rows = [("pkg/", b""), ("pkg/A.class", b"fake code"), ("pkg/B.class", b"other code")]
        build(first, rows, 2020); build(second, list(reversed(rows)), 2021)
        build(changed, [*rows[:2], ("pkg/B.class", b"changed code")], 2020)
        def proof(path):
            return stock._runtime_generated_members(path, path.stat().st_size, stock._file_sha256(path))
        self.assertNotEqual(stock._file_sha256(first), stock._file_sha256(second))
        self.assertEqual(proof(first), proof(second))
        self.assertNotEqual(proof(first), proof(changed))
        self.assertEqual(proof(first)["members"], 3)
        self.assertEqual(proof(first)["file_members"], 2)
        for index, malformed in enumerate((
                [("pkg/A.class", b"ok"), ("pkg/A.class", b"duplicate")],
                [("pkg/../A.class", b"escape")], [("pkg", b"file"), ("pkg/A.class", b"conflict")])):
            target = self.root / f"invalid-jar-{index}"
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                build(target, malformed, 2020)
            with self.assertRaises(ValueError):
                proof(target)
        link = self.root / "linked.jar"
        with zipfile.ZipFile(link, "w") as jar:
            info = zipfile.ZipInfo("bad-link")
            info.create_system = 3
            info.external_attr = (stat.S_IFLNK | 0o777) << 16
            jar.writestr(info, b"regular-name")
        with self.assertRaisesRegex(ValueError, "unsupported generated"):
            proof(link)
        unsupported = self.root / "unsupported-method.jar"
        with zipfile.ZipFile(unsupported, "w", compression=zipfile.ZIP_BZIP2) as jar:
            jar.writestr("pkg/A.class", b"fake code")
        with self.assertRaisesRegex(ValueError, "unsupported generated"):
            proof(unsupported)

    def test_current_restored_closure_keeps_raw_upstream_and_exact_generated_member_pin(self):
        import port_delta
        staged = self.stage()
        home = self.root / "closure-home"
        self.restore(home, archive_path=self.output, expected_sha256=staged["archive_sha256"])
        root = self.root / "checkout"
        root.mkdir(mode=0o700)
        def put(relative, data):
            path = root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            return path
        control_path = "client-testkit/build.gradle"
        control = put(control_path, b"fake reviewed build config")
        generated = root / stock._RUNTIME_PROOF_GENERATED_PATH
        generated.parent.mkdir(parents=True)
        with zipfile.ZipFile(generated, "w") as jar:
            jar.writestr("pkg/Generated.class", b"generated dependency code")
            jar.writestr("pkg/Other.class", b"other code")
        g_sha = stock._file_sha256(generated)
        members = stock._runtime_generated_members(generated, generated.stat().st_size, g_sha)
        upstream_path = next(name for name in self.payloads if name.startswith("caches/modules-2/files-2.1/"))
        upstream_bytes = self.payloads[upstream_path]
        upstream = (hashlib.sha256(upstream_bytes).hexdigest(), len(upstream_bytes), Path(upstream_path).name)
        upstream_pin = hashlib.sha256(json.dumps([upstream], separators=(",", ":")).encode()).hexdigest()
        companion = put("companion/build/libs/" + stock._RUNTIME_PROOF_COMPANION_NAME, b"fake exact Companion")
        companion_pin = (companion.stat().st_size, stock._file_sha256(companion))
        receipt = {"schema": 1, "input_sha256": "a"*64, "jar_sha256": companion_pin[1],
                   "id": "moddedmc-companion", "version": "0.1.0", "minecraft": "26.4.1"}
        put("companion/build/libs/" + stock._RUNTIME_PROOF_COMPANION_NAME + ".freshness.json", json.dumps(receipt).encode())
        java = put("client-testkit/src/main/java/Test.java", b"class Test {}")
        cls = put("client-testkit/build/classes/java/main/Test.class", b"test class")
        def fingerprint(relative, data):
            return hashlib.sha256(relative.encode() + b"\0" + hashlib.sha256(data).digest()).hexdigest()
        source_sha = fingerprint("src/main/java/Test.java", java.read_bytes())
        class_sha = fingerprint("build/classes/java/main/Test.class", cls.read_bytes())
        class_receipt = (source_sha + ":" + class_sha).encode()
        put("client-testkit/build/testkit-classes.sha256", class_receipt)
        testkit = {"source_files": 1, "source_sha256": source_sha, "class_files": 1,
                   "classes_sha256": class_sha, "receipt_sha256": hashlib.sha256(class_receipt).hexdigest()}
        standalone = self.root / "standalone.stdout"
        linked = self.root / "linked.stdout"
        def logs():
            generated_row = (stock._file_sha256(generated), generated.stat().st_size, stock._RUNTIME_PROOF_GENERATED)
            companion_row = (companion_pin[1], companion_pin[0], stock._RUNTIME_PROOF_COMPANION_NAME)
            marker = stock._RUNTIME_LOOM["caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json"][1]
            for file, rows in ((standalone, [upstream, generated_row]), (linked, [upstream, generated_row, companion_row])):
                file.write_text("[stock-runtime] original-minecraft-metadata-sha256=" + marker + "\n" +
                    "".join("stock-runtime-artifact %s %d %s\n" % tuple(row) for row in rows) +
                    f"Verified offline stock runtime artifacts: {len(rows)}; exact Linux native classifiers: 0\nBUILD SUCCESSFUL in 1s\n")
        logs()
        assets = {"client_verified": True, "index_verified": True, "objects_verified": 5404,
                  "objects_expected": 5404, "missing": 0, "changed": 0}
        head = "b"*40
        def git(selected_root, *args):
            self.assertEqual(selected_root, root)
            outputs = {("rev-parse", "--verify", "HEAD"): head + "\n",
                       ("rev-parse", "--show-toplevel"): str(root) + "\n",
                       ("rev-parse", "--verify", "HEAD:companion"): stock._RUNTIME_PROOF_COMPANION_TREE + "\n",
                       ("rev-parse", "--verify", "HEAD:client-testkit"): stock._RUNTIME_PROOF_TESTKIT_TREE + "\n"}
            return subprocess.CompletedProcess([], 0, outputs.get(tuple(args), "").encode(), b"")
        with (patch.object(port_delta, "_public_git", side_effect=git),
              patch.object(stock, "verify_worker", return_value=assets.copy()),
              patch.multiple(stock, _RUNTIME_PROOF_UPSTREAM_ROWS=1, _RUNTIME_PROOF_UPSTREAM_SHA=upstream_pin,
                             _RUNTIME_PROOF_GENERATED_SIZE=generated.stat().st_size, _RUNTIME_PROOF_MEMBERS=members,
                             _RUNTIME_PROOF_COMPANION=companion_pin, _RUNTIME_PROOF_TESTKIT=testkit,
                             _RUNTIME_PROOF_CONTROLS={control_path: (control.stat().st_size, stock._file_sha256(control))})):
            def verify():
                return stock.verify_restored_runtime(home, root, standalone, linked, manifest_sha256=self.manifest_pin, source_head=head)
            good = verify()
            self.assertEqual(good["status"], "runtime_artifacts_verified")
            self.assertFalse(good["runtime_ready"])
            self.assertFalse(good["offline_verified"])
            self.assertEqual(good["generated_member_proof"], members)
            self.assertEqual(good["generated_raw_sha256"], g_sha)
            # A clean newer checkout with changed Companion Java must not
            # treat the old exact A6 JAR and receipt as proof of new source.
            other_head = "c"*40
            def changed_companion(selected_root, *args):
                if args == ("rev-parse", "--verify", "HEAD"):
                    return subprocess.CompletedProcess([], 0, (other_head + "\n").encode(), b"")
                if args == ("rev-parse", "--verify", "HEAD:companion"):
                    return subprocess.CompletedProcess([], 0, (("d"*40) + "\n").encode(), b"")
                return git(selected_root, *args)
            with patch.object(port_delta, "_public_git", side_effect=changed_companion):
                with self.assertRaisesRegex(ValueError, "original independently proved client trees"):
                    stock.verify_restored_runtime(home, root, standalone, linked,
                                                  manifest_sha256=self.manifest_pin, source_head=other_head)
            (home / upstream_path).write_bytes(b"x" * len(upstream_bytes))
            with self.assertRaisesRegex(ValueError, "changed runtime archive member"):
                verify()
            (home / upstream_path).write_bytes(upstream_bytes)
            with linked.open("a") as stream:
                stream.write("stock-runtime-artifact %s %d %s\n" % upstream)
            with self.assertRaisesRegex(ValueError, "duplicate actual runtime artifact"):
                verify()
            logs()
            cls.write_bytes(b"new class output")
            with self.assertRaises(ValueError):
                verify()

    def test_runtime_closure_cli_requires_actual_logs_and_explicit_manifest_and_source(self):
        args = ["stock-inputs", "--gradle-home", str(self.home), "--verify-runtime-closure", str(self.root),
                "--runtime-manifest-sha256", self.manifest_pin, "--runtime-source-head", "b"*40,
                "--runtime-standalone-log", str(self.root/"standalone"), "--runtime-linked-log", str(self.root/"linked")]
        with (patch.object(stock, "verify_restored_runtime", return_value={"missing": 0, "changed": 0, "runtime_ready": False}) as verify,
              patch.object(stock, "auto_recover") as recover, redirect_stdout(io.StringIO())):
            self.assertEqual(mmc_port.main(args), 0)
            verify.assert_called_once_with(self.home, self.root, self.root/"standalone", self.root/"linked",
                                           manifest_sha256=self.manifest_pin, source_head="b"*40)
            recover.assert_not_called()
            verify.reset_mock()
            for bad in (args[:-2], args + ["--runtime-pf-emi-mirror", str(self.mirror)]):
                with self.assertRaises(SystemExit):
                    mmc_port.main(bad)
            verify.assert_not_called()



class StockLinuxCapabilityTests(unittest.TestCase):
    @staticmethod
    def digest(rows):
        return hashlib.sha256(json.dumps(rows, separators=(",", ":"), ensure_ascii=True).encode()).hexdigest()

    def test_flite_exact_package_fingerprint_keeps_debian_and_limits_ubuntu_noble(self):
        with patch.object(stock, "_runtime_flite_is_ubuntu_noble", return_value=False) as distro:
            debian = stock._runtime_flite_fingerprint(b"2.2-5\tinstalled\n", b"")
            self.assertEqual(debian, ("2.2-5", stock._RUNTIME_FLITE_SIGNED_FILES,
                ("/usr/share/doc/libflite1/changelog.Debian.gz", "/usr/share/lintian/overrides/libflite1"),
                "6117693559750ebf7400625b937b24063daed6dd57977d053bb26d011ba100a6",
                "9e35b2e03a939048a8dd9362c2297d5b65b462892e61af6d7dea5e522e1444a4"))
            distro.assert_not_called()
            self.assertIsNone(stock._runtime_flite_fingerprint(b"2.2-6build3\tinstalled\n", b""))
            distro.assert_called_once_with()
        with patch.object(stock, "_runtime_flite_is_ubuntu_noble", return_value=True) as distro:
            ubuntu = stock._runtime_flite_fingerprint(b"2.2-6build3\tinstalled\n", b"")
            self.assertEqual(ubuntu, ("2.2-6build3", stock._RUNTIME_FLITE_UBUNTU_NOBLE_SIGNED_FILES, (),
                "f127f9ef13383c48b56193a3e698dbc3f805bf5d1c21ad8f1adaf824e3a7024f",
                "9e35b2e03a939048a8dd9362c2297d5b65b462892e61af6d7dea5e522e1444a4"))
            distro.assert_called_once_with()
            self.assertEqual(set(ubuntu[1]), set(debian[1]))
            self.assertEqual(len(ubuntu[1]), 13)
            self.assertNotEqual(ubuntu[1], debian[1])
            self.assertEqual(self.digest([(name, *pin) for name, pin in sorted(ubuntu[1].items())]),
                             "0de7a57610caabfa1e03d5f562045c43baf3c40b73d28143f2fc58027801d2c3")
            for out, err in ((b"2.2-6build4\tinstalled\n", b""),
                             (b"2.2-6build3\tconfig-files\n", b""),
                             (b"2.2-7\tinstalled\n", b""),
                             (b"2.2-6build3\tinstalled\n", b"unexpected diagnostic")):
                with self.subTest(out=out, err=err):
                    self.assertIsNone(stock._runtime_flite_fingerprint(out, err))

    def test_flite_ubuntu_noble_identity_is_exact_not_id_like_or_duplicate(self):
        valid = b'ID=ubuntu\nVERSION_ID="24.04"\nVERSION_CODENAME=noble\n'
        self.assertTrue(stock._runtime_flite_ubuntu_noble_release(valid))
        for raw in (valid.replace(b"ID=ubuntu", b"ID=debian"),
                    valid.replace(b"VERSION_ID=\"24.04\"", b"VERSION_ID=\"22.04\""),
                    valid.replace(b"VERSION_CODENAME=noble", b"VERSION_CODENAME=jammy"),
                    valid + b"ID=ubuntu\n",
                    valid.replace(b"ID=ubuntu", b"ID_LIKE=ubuntu"),
                    valid.replace(b"ID=ubuntu", b'ID="ubuntu'),
                    valid + b"\0",
                    b"\xff"):
            with self.subTest(raw=raw):
                self.assertFalse(stock._runtime_flite_ubuntu_noble_release(raw))

    def test_exact_narrator_order_is_derived_from_unique_pinned_code_rows(self):
        self.assertEqual(len(stock._RUNTIME_NARRATOR_JAR_NAMES), 83)
        self.assertEqual(len(set(stock._RUNTIME_NARRATOR_JAR_NAMES)), 83)
        self.assertIn("text2speech-1.19.12.jar", stock._RUNTIME_NARRATOR_JAR_NAMES)
        self.assertIn("guava-33.8.0-jre.jar", stock._RUNTIME_NARRATOR_JAR_NAMES)
        self.assertNotIn("minecraft-merged-17175fa3e9-26.4.1.jar", stock._RUNTIME_NARRATOR_JAR_NAMES)
        b = "caches/modules-2/files-2.1/example/a/1/" + "a"*40 + "/a.jar"
        c = "caches/modules-2/files-2.1/example/b/1/" + "b"*40 + "/b.jar"
        pins = {b: (7, "1"*64), c: (11, "2"*64)}
        ordered = [("2"*64, 11, "b.jar"), ("1"*64, 7, "a.jar")]
        with (patch.object(stock, "_RUNTIME_NARRATOR_JAR_NAMES", ("b.jar", "a.jar")),
              patch.object(stock, "_RUNTIME_PROOF_UPSTREAM_ROWS", 2),
              patch.object(stock, "_RUNTIME_NARRATOR_ORDER_SHA", self.digest(ordered)),
              patch.object(stock, "_RUNTIME_PROOF_UPSTREAM_SHA", self.digest(sorted(ordered)))):
            paths, values = stock._runtime_narrator_code_rows(pins)
            self.assertEqual(paths, [(c, 11, "2"*64), (b, 7, "1"*64)])
            self.assertEqual(values, ordered)
            for bad in ({b: pins[b]},
                        {**pins, c: (10, "2"*64)},
                        {**pins, c.replace("/example/b/", "/another/b/"): pins[c]},
                        {b: pins[b], c.replace("/files-2.1/", "/generated/"): pins[c]}):
                with self.subTest(bad=bad):
                    with self.assertRaises(ValueError):
                        stock._runtime_narrator_code_rows(bad)

    @unittest.skipUnless(sys.platform == "linux" and platform.machine() == "x86_64", "Linux private runtime file semantics")
    def test_narrator_classpath_rechecks_real_regular_zip_and_refuses_noncode(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve() / "gradle"
            home.mkdir(mode=0o700)
            relative = "caches/modules-2/files-2.1/example/a/1/" + "a"*40 + "/a.jar"
            jar = home / relative
            jar.parent.mkdir(parents=True)
            manifest = home / stock._RUNTIME_RESTORED_MANIFEST
            manifest.write_bytes(b"reviewed manifest test envelope")
            manifest_pin = hashlib.sha256(manifest.read_bytes()).hexdigest()
            for entry, accepted in (("example/OnlyCode.class", True), ("not-code.ogg", False)):
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr(entry, b"synthetic non-musical test bytes")
                data = jar.read_bytes()
                pins = {relative: (len(data), hashlib.sha256(data).hexdigest())}
                ordered = [(pins[relative][1], len(data), "a.jar")]
                with (patch.object(stock, "_RUNTIME_PROOF_MANIFEST_BYTES", manifest.stat().st_size),
                      patch.object(stock, "_RUNTIME_PROOF_MANIFEST_SHA", manifest_pin),
                      patch.object(stock, "_RUNTIME_PROOF_CACHE_ROWS", 1),
                      patch.object(stock, "_RUNTIME_PROOF_CACHE_BYTES", len(data)),
                      patch.object(stock, "_runtime_manifest", return_value=pins),
                      patch.object(stock, "_RUNTIME_NARRATOR_JAR_NAMES", ("a.jar",)),
                      patch.object(stock, "_RUNTIME_PROOF_UPSTREAM_ROWS", 1),
                      patch.object(stock, "_RUNTIME_NARRATOR_ORDER_SHA", self.digest(ordered)),
                      patch.object(stock, "_RUNTIME_PROOF_UPSTREAM_SHA", self.digest(ordered))):
                    if accepted:
                        paths, receipt = stock._runtime_narrator_classpath(home)
                        self.assertEqual(paths, [jar])
                        self.assertEqual(receipt["ordinary_code_classpath_rows"], ordered)
                        jar.write_bytes(data + b"changed")
                        with self.assertRaisesRegex(ValueError, "changed exact runtime proof file"):
                            stock._runtime_narrator_classpath(home)
                    else:
                        with self.assertRaisesRegex(ValueError, "code-only archive"):
                            stock._runtime_narrator_classpath(home)

    def test_narrator_target_jdeps_only_exact_known_off_platform_rows(self):
        linux = (
            b"   com.mojang.text2speech.NarratorLinux -> com.google.common.util.concurrent.ThreadFactoryBuilder guava-33.8.0-jre.jar\n"
            b"   com.mojang.text2speech.NarratorLinux -> com.sun.jna.Pointer jna-5.19.1-mojang.jar\n"
        )
        linux += b"".join(b"   com.mojang.text2speech." + name + b" -> com.sun.jna." + target +
                          b" jna-5.19.1-mojang.jar\n" for name in (
                              b"NarratorLinux$FliteLibrary", b"NarratorLinux$FliteLibrary$CmuUsKal16")
                          for target in (b"Native", b"NativeLibrary", b"Pointer"))
        names = (b"Client", b"NSObject", b"Proxy", b"RuntimeUtils", b"annotations.Msg")
        lines = [b"   com.mojang.text2speech.NarratorMac -> ca.weblite.objc." + name + b" not found\n"
                 for name in names]
        heading = b"text2speech-1.19.12.jar -> not found\n"
        full = linux + heading + b"".join(lines)
        self.assertEqual(stock._runtime_narrator_target_dependencies(linux, b""), [])
        self.assertEqual(stock._runtime_narrator_target_dependencies(full, b""),
                         sorted("ca.weblite.objc." + n.decode() for n in names))
        for output, error in ((linux + heading, b""), (linux + b"".join(lines), b""),
                              (linux + heading + b"".join(lines[:-1]), b""),
                              (full + lines[0], b""), (full + heading, b""),
                              (full.replace(b"NarratorMac", b"NarratorLinux"), b""),
                              (full.replace(b"RuntimeUtils", b"Unexpected"), b""),
                              (full.replace(b"guava-33.8.0-jre.jar", b"other-guava.jar"), b""),
                              (full.replace(b"jna-5.19.1-mojang.jar", b"other-jna.jar"), b""),
                              (full.replace(b"com.sun.jna.Pointer", b"com.sun.jna.Unexpected", 1), b""),
                              (full + linux, b""), (full, b"not found")):
            with self.subTest(output=output[-100:], stderr=error):
                with self.assertRaises(ValueError):
                    stock._runtime_narrator_target_dependencies(output, error)

    @unittest.skipUnless(sys.platform == "linux" and platform.machine() == "x86_64", "Linux exact original code file semantics")
    def test_four_narrator_tools_match_actual_original_local_archive_members(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            jdk = root / "jdk-25.0.5+8"
            tools = {name: ("inert exact " + name).encode() for name in ("java", "javac", "javap", "jdeps")}
            (jdk / "bin").mkdir(parents=True)
            for name, data in tools.items():
                path = jdk / "bin" / name
                path.write_bytes(data)
                path.chmod(0o700)
            raw = root / "jdk.tar.gz"
            def archive(duplicate=False):
                with tarfile.open(raw, "w:gz") as output:
                    for name in tuple(tools) + (("java",) if duplicate else ()):
                        member = tarfile.TarInfo("jdk-25.0.5+8/bin/" + name)
                        member.size = len(tools[name])
                        member.mode = 0o755
                        output.addfile(member, io.BytesIO(tools[name]))
                return ("jdk.tar.gz", "fixed-jdk.tar.gz", raw.stat().st_size,
                        hashlib.sha256(raw.read_bytes()).hexdigest())
            expected = {name: (len(tools[name]), hashlib.sha256(tools[name]).hexdigest())
                        for name in ("java", "javac")}
            with patch.object(stock, "_RUNTIME_NARRATOR_JAVA_TOOLS", expected):
                with patch.object(stock, "STOCK_CODE_INPUTS", {"jdk": archive()}):
                    got = stock._runtime_narrator_jdk_tools(jdk, raw)
                    self.assertEqual(set(got), set(tools))
                    self.assertEqual(got["java"][1], expected["java"])
                    (jdk / "bin/javap").write_bytes(b"modified installed tool")
                    with self.assertRaisesRegex(ValueError, "changed exact runtime proof file"):
                        stock._runtime_narrator_jdk_tools(jdk, raw)
                    (jdk / "bin/javap").write_bytes(tools["javap"])
                with patch.object(stock, "STOCK_CODE_INPUTS", {"jdk": archive(duplicate=True)}):
                    with self.assertRaisesRegex(ValueError, "exact original JDK tool archive member"):
                        stock._runtime_narrator_jdk_tools(jdk, raw)

    @unittest.skipUnless(sys.platform == "linux" and platform.machine() == "x86_64", "Linux private output semantics")
    def test_explicit_local_capability_keeps_both_prereqs_and_never_claims_gameplay(self):
        import port_clients
        assets = {"client_verified": True, "index_verified": True, "objects_verified": 5404,
                  "objects_expected": 5404, "missing": [], "changed": []}
        graphic = {"authenticated_xvfb": True, "actual_egl_llvmpipe": {"status": "ACTUAL_EGL_LLVMPIPE_PASS"},
                   "private_pulse_null_sink": True, "game_audio_qualified": False}
        narrator = {"narrator_runtime_ready": True, "speech_audio_qualified": False,
                    "ordinary_code_classpath_sha256": stock._RUNTIME_NARRATOR_ORDER_SHA}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            home = root / "gradle"
            home.mkdir(mode=0o700)
            jdk, raw = root / "jdk", root / "raw"
            with (patch.object(stock, "verify_worker", side_effect=lambda _: dict(assets)),
                  patch.object(port_clients, "verify_linux_stock_graphics", return_value=graphic) as gfx,
                  patch.object(stock, "verify_linux_stock_narrator", return_value=narrator) as voice,
                  patch.object(stock, "auto_recover") as recover, patch.object(stock, "stage") as stage):
                out = root / "new"
                report = stock.verify_linux_stock_client_capabilities(home, jdk, raw, out)
                self.assertTrue(report["ok"])
                self.assertFalse(report["runtime_ready"])
                self.assertFalse(report["stock_gameplay_qualified"])
                self.assertFalse(report["linux_client_capabilities"]["narrator"]["speech_audio_qualified"])
                self.assertEqual(json.loads((out / "client-capabilities-terminal.json").read_bytes()), report)
                gfx.assert_called_once_with(out / "graphics")
                voice.assert_called_once_with(home, jdk, raw, out / "narrator")
                with self.assertRaisesRegex(ValueError, "new owner-private"):
                    stock.verify_linux_stock_client_capabilities(home, jdk, raw, out)
                gfx.side_effect = ValueError("missing EGL")
                voice.reset_mock()
                red = stock.verify_linux_stock_client_capabilities(home, jdk, raw, root / "red")
                self.assertFalse(red["ok"])
                self.assertEqual(red["capability_failures"], ["graphics"])
                self.assertIn("narrator", red["linux_client_capabilities"])
                voice.assert_called_once_with(home, jdk, raw, root / "red/narrator")
                recover.assert_not_called()
                stage.assert_not_called()

    def test_capability_cli_is_explicit_local_and_never_recovers(self):
        from contextlib import redirect_stderr
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            home, jdk, raw, out = (root / k for k in ("home", "jdk", "raw", "out"))
            args = ["stock-inputs", "--gradle-home", str(home), "--verify-linux-client-capabilities", str(out),
                    "--capability-jdk", str(jdk), "--capability-jdk-archive", str(raw)]
            ready = {"missing": [], "changed": [], "wrapper_present": True, "ok": True, "runtime_ready": False,
                     "stock_gameplay_qualified": False, "status": "linux_client_capabilities_verified"}
            with (patch.object(stock, "verify_linux_stock_client_capabilities", return_value=ready) as actual,
                  patch.object(stock, "auto_recover") as recover,
                  redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO())):
                self.assertEqual(mmc_port.main(args), 0)
                actual.assert_called_once_with(home, jdk, raw, out)
                actual.reset_mock()
                for bad in (args[:-2], args + ["--modal-volume", "other"],
                            args + ["--runtime-manifest-sha256", "a"*64],
                            ["stock-inputs", "--gradle-home", str(home), "--capability-jdk", str(jdk)],
                            args + ["--auto-recover"]):
                    with self.assertRaises(SystemExit):
                        mmc_port.main(bad)
                actual.assert_not_called()
                actual.return_value = {**ready, "ok": False, "status": "linux_client_capability_failed"}
                self.assertEqual(mmc_port.main(args), 1)
                recover.assert_not_called()

class StockCodeInputAuthorityTests(unittest.TestCase):
    def test_named_raw_native_and_stock_inputs_keep_distinct_exact_pins(self):
        pins = stock.STOCK_CODE_INPUTS
        self.assertEqual(set(pins), {"jdk", "gradle", "pwsh", "pf-emi", "minecraft-server",
                                     "minecraft-version-info", "rustup"})
        self.assertEqual(len({row[0] for row in pins.values()}), len(pins))
        self.assertEqual(len({row[1] for row in pins.values()}), len(pins))
        self.assertEqual(pins["minecraft-server"],
                         ("server.jar", "stock-26.4.1-server-20079a47.jar", 64187408,
                          "ca9ff6a1b27e603d4abb3660eb00884019675471f8cfe99a4f4659d2c79ffa96"))
        self.assertEqual(pins["minecraft-version-info"],
                         ("mojang_minecraft_info.json", "stock-26.4.1-version-info-2e78ccd2.json",
                          47944, "357e97fcea9159ae972397c8dcc6936b54725a203f9058f92cff145f87b4fcf2"))
        self.assertEqual(pins["rustup"],
                         ("rustup-init-x86_64-linux-gnu", "stock-26.4.1-code-rustup-init-x86_64-linux-gnu",
                          21372136, "dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13"))


class StockCodeInputTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.payload = b"fake exact official archive bytes"
        self.pin = ("code.tar", "fixed-code.tar", len(self.payload),
                    hashlib.sha256(self.payload).hexdigest())
        self.patch = patch.object(stock, "STOCK_CODE_INPUTS", {"jdk": self.pin})
        self.patch.start()
        self.addCleanup(self.patch.stop)

    class Missing(Exception):
        pass

    class FakeVolume:
        def __init__(self, missing):
            self.missing = missing
            self.files = {}
            self.calls = []

        def listdir(self, path, recursive=False):
            self.calls.append(("list", path))
            if path not in self.files:
                raise self.missing()
            if recursive:
                raise AssertionError("unbounded listing")

        def read_file(self, path):
            self.calls.append(("read", path))
            raw = self.files[path]
            yield raw[:3]
            yield raw[3:]

        def batch_upload(self, *, force):
            volume = self
            self.calls.append(("upload", force))
            if force:
                raise AssertionError("overwrite")
            class Batch:
                def __enter__(self):
                    self.staged = {}
                    return self

                def put_file(self, local, remote):
                    if remote in volume.files:
                        raise AssertionError("overwrite")
                    self.staged[remote] = Path(local).read_bytes()

                def __exit__(self, typ, value, tb):
                    if typ is None:
                        volume.files.update(self.staged)
            return Batch()

    def test_each_verified_code_input_backup_and_fresh_restore(self):
        root = self.root / "original"
        root.mkdir(mode=0o700)
        (root / self.pin[0]).write_bytes(self.payload)
        vol = self.FakeVolume(self.Missing)
        result = stock._code_input_exchange(vol, self.Missing, root, "jdk", True)
        self.assertEqual(result["status"], "backed_up")
        self.assertTrue(result["published"])
        self.assertTrue(result["remote_full_readback"])
        remote = "/" + self.pin[1]
        self.assertEqual(vol.files, {remote: self.payload,
                                     remote + ".sha256": (self.pin[3] + "  " + self.pin[1] + "\n").encode()})
        self.assertEqual(vol.calls, [("list", remote), ("list", remote + ".sha256"),
                                     ("upload", False), ("read", remote), ("read", remote + ".sha256")])
        vol.calls.clear()
        result = stock._code_input_exchange(vol, self.Missing, root, "jdk", True)
        self.assertFalse(result["published"])
        self.assertNotIn(("upload", False), vol.calls)
        fresh = self.root / "fresh"
        result = stock._code_input_exchange(vol, self.Missing, fresh, "jdk", False)
        self.assertEqual(result["status"], "restored")
        self.assertTrue(result["remote_full_readback"])
        self.assertEqual((fresh / self.pin[0]).read_bytes(), self.payload)
        self.assertEqual((fresh / self.pin[0]).stat().st_nlink, 1)
        vol.calls.clear()
        self.assertEqual(stock._code_input_exchange(vol, self.Missing, fresh, "jdk", False)["status"],
                         "verified_local")
        self.assertEqual(vol.calls, [])

    def test_upload_reads_only_verified_stage_even_if_original_changes(self):
        root = self.root / "original"
        root.mkdir(mode=0o700)
        original = root / self.pin[0]
        original.write_bytes(self.payload)
        before = self.payload
        remote = "/" + self.pin[1]
        class MutatingVolume(self.FakeVolume):
            def batch_upload(inner, *, force):
                batch = super().batch_upload(force=force)
                put = batch.put_file
                def mutating_put(local, name):
                    if name == remote:
                        if Path(local) == original:
                            raise AssertionError("upload must not read mutable original")
                        original.write_bytes(b"X" * len(before))
                    return put(local, name)
                batch.put_file = mutating_put
                return batch
        vol = MutatingVolume(self.Missing)
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            stock._code_input_exchange(vol, self.Missing, root, "jdk", True)
        self.assertEqual(original.read_bytes(), b"X" * len(before))
        self.assertEqual(vol.files[remote], before)
        self.assertEqual(vol.files[remote + ".sha256"],
                         (self.pin[3] + "  " + self.pin[1] + "\n").encode())
        self.assertEqual(list(root.iterdir()), [original])

    @unittest.skipUnless(os.name == "posix", "POSIX directory ownership/mode")
    def test_existing_nonprivate_code_input_directory_is_not_changed(self):
        root = self.root / "broad"
        root.mkdir(mode=0o700)
        root.chmod(0o755)
        vol = self.FakeVolume(self.Missing)
        with self.assertRaisesRegex(ValueError, "owned and private"):
            stock._code_input_exchange(vol, self.Missing, root, "jdk", False)
        self.assertEqual(vol.calls, [])
        self.assertEqual(root.stat().st_mode & 0o777, 0o755)
        self.assertEqual(list(root.iterdir()), [])
        with patch.dict(os.environ, {}, clear=True), patch.object(stock.subprocess, "run") as child:
            with self.assertRaisesRegex(ValueError, "owned and private"):
                stock.stock_code_inputs(root, ["jdk"], volume="volume", profile="selected", workspace="expected")
            child.assert_not_called()

    def test_missing_partial_corrupt_or_unsafe_code_input_never_overwrites(self):
        vol = self.FakeVolume(self.Missing)
        fresh = self.root / "fresh"
        self.assertEqual(stock._code_input_exchange(vol, self.Missing, fresh, "jdk", False)["status"],
                         "not_backed_up")
        remote = "/" + self.pin[1]
        vol.files[remote] = self.payload
        with self.assertRaisesRegex(ValueError, "partial"):
            stock._code_input_exchange(vol, self.Missing, fresh, "jdk", False)
        self.assertFalse((fresh / self.pin[0]).exists())
        vol.files[remote + ".sha256"] = b"wrong"
        with self.assertRaisesRegex(ValueError, "remote readback or staged copy mismatch"):
            stock._code_input_exchange(vol, self.Missing, fresh, "jdk", False)
        self.assertFalse((fresh / self.pin[0]).exists())
        self.assertEqual(list(fresh.iterdir()), [])
        (fresh / self.pin[0]).write_bytes(b"wrong")
        vol.calls.clear()
        with self.assertRaisesRegex(ValueError, "wrong size"):
            stock._code_input_exchange(vol, self.Missing, fresh, "jdk", True)
        self.assertEqual(vol.calls, [])
        self.assertEqual((fresh / self.pin[0]).read_bytes(), b"wrong")
        with self.assertRaisesRegex(ValueError, "unknown pinned"):
            stock._code_input_exchange(vol, self.Missing, fresh, "../other", False)
        # Identical bytes through a hard link still cannot be uploaded.
        (fresh / self.pin[0]).unlink()
        original = self.root / "original-code"
        original.write_bytes(self.payload)
        try:
            os.link(original, fresh / self.pin[0])
        except OSError as exc:
            self.skipTest(str(exc))
        with self.assertRaisesRegex(ValueError, "linked"):
            stock._code_input_exchange(vol, self.Missing, fresh, "jdk", True)
        self.assertEqual(vol.calls, [])
        self.assertEqual(original.read_bytes(), self.payload)
        (fresh / self.pin[0]).unlink()
        vol.files[remote] = b"X" * len(self.payload)
        vol.files[remote + ".sha256"] = (self.pin[3] + "  " + self.pin[1] + "\n").encode()
        with self.assertRaisesRegex(ValueError, "remote readback or staged copy mismatch"):
            stock._code_input_exchange(vol, self.Missing, fresh, "jdk", False)
        self.assertFalse((fresh / self.pin[0]).exists())

    def test_explicit_asset_cli_profile_refuses_ambient_context_without_changing_legacy(self):
        for key in ("MODAL_TOKEN_ID", "MODAL_TOKEN_SECRET", "MODAL_SERVER_URL", "MODAL_ENVIRONMENT"):
            with self.subTest(key=key), patch.dict(os.environ, {key: "inert-not-for-output"}, clear=True):
                with patch.object(stock.subprocess, "run") as run:
                    with self.assertRaises(ValueError) as error:
                        stock._modal_cli_env("selected")
                    self.assertEqual(str(error.exception), "clear ambient " + key + " before explicit Stock asset recovery")
                    self.assertEqual(stock._modal_cli_env(), {key: "inert-not-for-output"})
                    run.assert_not_called()
        overrides = {"MODAL_PROFILE": "other", "MODAL_CONFIG_PATH": "explicit-config", "UNRELATED": "kept"}
        with patch.dict(os.environ, overrides, clear=True):
            self.assertEqual(stock._modal_cli_env("selected"), {**overrides, "MODAL_PROFILE": "selected"})
            self.assertEqual(stock._modal_cli_env(), overrides)
            with self.assertRaisesRegex(ValueError, "invalid Modal profile"):
                stock._modal_cli_env("not valid")

    def test_explicit_code_input_profile_rejects_override_and_checks_receipt(self):
        with patch.dict(os.environ, {"MODAL_TOKEN_ID": "not-read"}, clear=True):
            with patch.object(stock.subprocess, "run") as run:
                with self.assertRaisesRegex(ValueError, "clear ambient MODAL_TOKEN_ID"):
                    stock.stock_code_inputs(self.root, ["jdk"], volume="volume", profile="selected",
                                             workspace="expected")
                run.assert_not_called()
        receipt = {"runtime_ready": False, "identity_verified": True,
                   "inputs": [{"input": "jdk", "status": "not_backed_up"}]}
        with patch.dict(os.environ, {"MODAL_PROFILE": "another", "MODAL_CONFIG_PATH": "explicit-config",
                                    "UNRELATED": "not-forwarded"}, clear=True):
            with patch.object(stock.subprocess, "run", return_value=subprocess.CompletedProcess(
                    [], 0, json.dumps(receipt).encode(), b"PRIVATE SDK OUTPUT")) as run:
                self.assertEqual(stock.stock_code_inputs(self.root, ["jdk"], volume="volume",
                                                         profile="selected", workspace="expected"), receipt)
                self.assertEqual(run.call_args.kwargs["env"],
                                 {"MODAL_PROFILE": "selected", "MODAL_CONFIG_PATH": "explicit-config"})
                self.assertIn("-I", run.call_args.args[0])
                self.assertEqual(json.loads(run.call_args.args[0][-1])[1:], [["jdk"], "volume", "expected", False])
            bad = dict(receipt, runtime_ready=True)
            with patch.object(stock.subprocess, "run", return_value=subprocess.CompletedProcess(
                    [], 0, json.dumps(bad).encode(), b"")):
                with self.assertRaisesRegex(RuntimeError, "invalid Stock code input transfer receipt"):
                    stock.stock_code_inputs(self.root, ["jdk"], volume="volume", profile="selected",
                                             workspace="expected")
            with patch.object(stock.subprocess, "run", return_value=subprocess.CompletedProcess(
                    [], 3, b"", b"PRIVATE SDK ERROR")):
                with self.assertRaisesRegex(RuntimeError, "explicit identity and exact named pair"):
                    stock.stock_code_inputs(self.root, ["jdk"], volume="volume", profile="selected",
                                             workspace="expected")


    def test_hydrated_workspace_refusal_never_touches_volume(self):
        from types import ModuleType, SimpleNamespace
        from unittest.mock import Mock
        import sys
        import importlib.metadata
        modal = ModuleType("modal")
        exception = ModuleType("modal.exception")
        exception.NotFoundError = self.Missing
        ws = SimpleNamespace(name=None)
        def hydrate():
            ws.name = "different"
        ws.hydrate = hydrate
        modal.Client = SimpleNamespace(from_env=Mock(return_value=object()))
        modal.Workspace = SimpleNamespace(from_context=Mock(return_value=ws))
        modal.Volume = SimpleNamespace(from_name=Mock())
        with patch.dict(sys.modules, {"modal": modal, "modal.exception": exception}):
            with patch.object(importlib.metadata, "version", return_value="1.7.1"):
                with self.assertRaisesRegex(ValueError, "workspace identity not verified"):
                    stock._code_input_modal_child(self.root, ["jdk"], "volume", "expected", False)
        self.assertEqual(ws.name, "different")
        modal.Volume.from_name.assert_not_called()
