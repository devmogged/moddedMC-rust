"""Private stock input recovery on a tiny pinned fixture."""

from contextlib import redirect_stdout
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import mmc_port
import port_stock_inputs as stock


class StockInputVersionPins(unittest.TestCase):
    def test_stock_pins_match_current_companion_release(self):
        properties = (Path(__file__).resolve().parents[1] / "companion/gradle.properties").read_text()
        version, = [line.split("=", 1)[1] for line in properties.splitlines()
                    if line.startswith("minecraft_version=")]
        self.assertEqual(version, "26.4.1")
        # Exact client and asset-index metadata from the release's pinned Mojang
        # version JSON, not an ambient cache or an asset download.
        self.assertEqual(stock.CLIENT, ("26.4.1/minecraft-client.jar", 42629497,
                                       "c51ee711a01fe08367403248f57ab6be85b372ac"))
        self.assertEqual(stock.INDEX, ("assets/indexes/26.4.1-36.json", 626816,
                                      "0ce67b61b37acccf33b9851b92095c2b8343f9a9"))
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
