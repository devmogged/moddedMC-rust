"""Private stock input recovery on a tiny pinned fixture."""

from contextlib import redirect_stdout
import ast
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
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


    def test_current_runtime_mirror_manifest_is_complete_and_pinned(self):
        manifest = stock.read_runtime_mirror()
        rows = manifest["files"]
        paths = [row["path"] for row in rows]
        self.assertEqual(len(rows), 197)
        self.assertEqual(paths, sorted(set(paths)))
        self.assertEqual(sum(row["bytes"] for row in rows), 91370865)
        jars = [row for row in rows if row["path"].endswith(".jar")]
        poms = [row for row in rows if row["path"].endswith(".pom")]
        modules = [row for row in rows if row["path"].endswith(".module")]
        self.assertEqual((len(jars), len(poms), len(modules)), (83, 106, 8))
        base = {":".join(row["coord"].split(":")[:3]) for row in jars}
        self.assertEqual(len(base), 70)
        self.assertFalse(base - {row["coord"] for row in poms})
        for row in rows:
            group, artifact, version, *classifier = row["coord"].split(":")
            self.assertEqual(Path(row["path"]).parent.as_posix(),
                             f"{group.replace('.', '/')}/{artifact}/{version}")
            suffix = "-" + classifier[0] if classifier else ""
            self.assertEqual(Path(row["path"]).stem, f"{artifact}-{version}{suffix}")
        self.assertEqual(len({Path(row["path"]).name for row in jars} | {manifest["generated"]["name"]}), 84)
        self.assertNotIn(manifest["generated"]["name"], {Path(path).name for path in paths})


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

    def _runtime_fixture(self, code=b"code fixture"):
        rows, cache_files = [], []
        directory = self.home / "caches/modules-2/files-2.1/example.code/demo/1"
        for name, data in (("demo-1.jar", code), ("demo-1.pom", b"pom fixture")):
            row = dict(path=f"example/code/demo/1/{name}", coord="example.code:demo:1",
                       mode="standard", bytes=len(data), sha256=hashlib.sha256(data).hexdigest())
            cache = directory / hashlib.sha1(data).hexdigest().lstrip("0") / name
            cache.parent.mkdir(parents=True)
            cache.write_bytes(data)
            rows.append(row)
            cache_files.append(cache)
        self.enterContext(patch.object(stock, "read_runtime_mirror", return_value=dict(
            minecraft="26.4.1", platform="linux-amd64", files=rows,
            generated=dict(name="generated.jar", bytes=1, sha256="1" * 64))))
        return rows, cache_files

    @unittest.skipUnless(sys.platform.startswith("linux") and os.uname().machine in ("x86_64", "amd64"),
                         "reviewed runtime staging is Linux x86_64 only")
    def test_stage_runtime_mirror_exact_local_scope_and_no_replace(self):
        rows, sources = self._runtime_fixture()
        (self.home / "gradle.properties").write_text("private")
        (sources[0].parent / "unreviewed.jar").write_bytes(b"not selected")
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(mmc_port.main(["stock-inputs", "--gradle-home", str(self.home),
                                            "--stage-runtime-mirror", str(self.output)]), 0)
        report = json.loads(output.getvalue())
        self.assertEqual((report["runtime_files"], report["missing"], report["changed"]), (2, 0, 0))
        self.assertEqual({p.relative_to(self.output).as_posix() for p in self.output.rglob("*") if p.is_file()},
                         {row["path"] for row in rows})
        for row, source in zip(rows, sources, strict=True):
            self.assertEqual((self.output / row["path"]).read_bytes(), source.read_bytes())
        with self.assertRaises(ValueError):
            stock.stage_runtime_mirror(self.home, self.output)
        collision = self.output.parent / "collision"
        collision.mkdir()
        spare = self.output.parent / "spare"
        spare.mkdir()
        with self.assertRaises(FileExistsError):
            stock._publish_runtime_directory(spare, collision)
        self.assertTrue(collision.is_dir() and spare.is_dir())

    @unittest.skipUnless(sys.platform.startswith("linux") and os.uname().machine in ("x86_64", "amd64"),
                         "reviewed runtime staging is Linux x86_64 only")
    def test_stage_runtime_mirror_refuses_missing_changed_linked_or_ambiguous_inputs(self):
        rows, sources = self._runtime_fixture()
        first = sources[0]
        original = first.read_bytes()
        first.unlink()
        with self.assertRaisesRegex(ValueError, "missing or changed"):
            stock.stage_runtime_mirror(self.home, self.output)
        first.write_bytes(b"x" * len(original))
        with self.assertRaisesRegex(ValueError, "missing or changed"):
            stock.stage_runtime_mirror(self.home, self.output)
        first.unlink()
        first.symlink_to(sources[1])
        with self.assertRaisesRegex(ValueError, "linked or indirect"):
            stock.stage_runtime_mirror(self.home, self.output)
        first.unlink()
        first.write_bytes(original)
        duplicate = first.parent.parent / "0" / first.name
        duplicate.parent.mkdir()
        duplicate.write_bytes(original)
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            stock.stage_runtime_mirror(self.home, self.output)
        self.assertFalse(self.output.exists())
        self.assertEqual(first.read_bytes(), original)

    @unittest.skipUnless(sys.platform.startswith("linux") and os.uname().machine in ("x86_64", "amd64"),
                         "reviewed runtime staging is Linux x86_64 only")
    def test_stage_runtime_mirror_accepts_only_identical_canonical_sha1_aliases(self):
        rows, sources = self._runtime_fixture(b"code fixture 161")
        first = sources[0]
        original = first.read_bytes()
        digest = hashlib.sha1(original).hexdigest()
        self.assertTrue(digest.startswith("00"))
        self.assertEqual(first.parent.name, digest.lstrip("0"))
        full = first.parent.parent / digest / first.name
        full.parent.mkdir()
        full.write_bytes(b"x" * len(original))
        with self.assertRaisesRegex(ValueError, "missing or changed.*alias"):
            stock.stage_runtime_mirror(self.home, self.output)
        self.assertFalse(self.output.exists())
        self.assertEqual(first.read_bytes(), original)
        self.assertEqual(full.read_bytes(), b"x" * len(original))
        full.write_bytes(original)
        third = first.parent.parent / "1" / first.name
        third.parent.mkdir()
        third.write_bytes(original)
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            stock.stage_runtime_mirror(self.home, self.output)
        self.assertFalse(self.output.exists())
        self.assertEqual(third.read_bytes(), original)
        third.unlink()
        third.parent.rmdir()
        report = stock.stage_runtime_mirror(self.home, self.output)
        self.assertEqual(report["runtime_files"], 2)
        self.assertEqual((self.output / rows[0]["path"]).read_bytes(), original)
        self.assertEqual(first.read_bytes(), original)
        self.assertEqual(full.read_bytes(), original)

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

