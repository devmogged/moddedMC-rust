"""Exercise the Modrinth intake against local archives and synthetic metadata."""

import contextlib
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_intake as intake
import port_suite


def resource(item):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        recipe = {"type": "minecraft:crafting_shapeless", "ingredients": ["stick"], "result": {"id": item}}
        archive.writestr("data/sample/recipe/sticks.json", json.dumps(recipe))
    return out.getvalue()


def file(blob, *, project="Ab", version="1", path="mods/test.jar", server="required"):
    return dict(path=path, fileSize=len(blob), env=dict(server=server),
                hashes=dict(sha512=hashlib.sha512(blob).hexdigest()),
                downloads=[f"https://cdn.modrinth.com/data/{project}/versions/{version}/Example%20Mod.jar"])


class IntakeTest(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))
        self.output = io.StringIO()
        self.enterContext(contextlib.redirect_stdout(self.output))
        self.enterContext(contextlib.redirect_stderr(self.output))
        self.get = self.enterContext(patch.object(intake.progress, "get", side_effect=AssertionError("network")))
        self.old = resource("paper")
        self.new = resource("book")
        self.jar = Path("local/test.jar")
        self.jar.parent.mkdir()
        self.jar.write_bytes(self.old)

    def pack(self, *entries):
        data = dict(formatVersion=1, game="minecraft", dependencies=dict(minecraft="26.3"), files=entries)
        with zipfile.ZipFile("pack.mrpack", "w") as archive:
            archive.writestr("modrinth.index.json", json.dumps(data))
            archive.writestr("overrides/config/anything.cfg", "ignored")

    def run_pack(self, out, *args, status=0):
        result = intake.main(["--mrpack", "pack.mrpack", "--jars", "local", "--out", "cache/" + out, *args])
        self.assertEqual(result, status, self.output.getvalue())
        return Path("cache", out)

    def test_snapshot_replay_reused_filename_and_paired_suite_manifest(self):
        self.pack(file(self.old), file(self.old, path="mods/graphics.jar", server="unsupported"),
                  file(self.old, path="mods/optional.jar", server="optional"),
                  dict(file(self.old, path="mods/unknown.jar"), downloads=["https://example.org/other.jar"]))
        first = self.run_pack("before")
        lock = first / "intake.lock.json"
        pinned = json.loads(lock.read_bytes())
        self.assertEqual(len(pinned["skipped"]), 3)
        self.assertEqual(pinned["overrides"], ["overrides/config/anything.cfg"])
        self.assertFalse(Path("overrides").exists())
        self.jar.write_bytes(self.new)
        self.pack(file(self.new, version="2"))
        second = self.run_pack("after", "--against", str(lock))
        manifest = port_suite.inputs([second / "changed.json"])
        self.assertEqual(Path(manifest[0]["against"]).read_bytes(), self.old)
        self.assertEqual(Path(manifest[0]["jar"]).read_bytes(), self.new)
        self.assertEqual(intake.main(["--locked", str(lock), "--against", str(lock), "--out", "cache/replay"]), 0)
        self.assertEqual((first / "manifest.json").read_bytes(), Path("cache/replay/manifest.json").read_bytes())
        self.assertEqual(json.loads(Path("cache/replay/changed.json").read_bytes()), [])
        self.get.assert_not_called()

    def test_data_pack_zip_can_reach_generation_from_a_locked_index(self):
        self.pack(file(self.old, path="world/datapacks/test.zip", server="optional"))
        self.jar.rename("local/test.zip")
        out = self.run_pack("new", "--include-optional")
        entries = port_suite.inputs([out / "manifest.json"])
        (_, pair), = port_suite.analyze(entries)
        self.assertIn("sample/recipe/sticks.json", pair[1].data)

    def test_reject_unsafe_ambiguous_and_corrupt_inputs_before_publishing_a_manifest(self):
        record = file(self.old)
        for files in [
            [record, record],
            [record, dict(record, path="mods/other.jar")],
            [dict(record, path="mods/../test.jar")],
            [dict(record, fileSize=True)],
            [dict(record, hashes=dict(sha512="e" * 128))],
            [dict(record, downloads=["https://cdn.modrinth.com/data/Ab/versions/1/%2e%2e%2fx.jar"])],
        ]:
            self.pack(*files)
            self.assertFalse(self.run_pack("unsafe", status=1).exists())
        self.assertEqual(intake.main(["--mrpack", "pack.mrpack", "--out", "unrelated"]), 1)
        self.assertFalse(Path("unrelated").exists())
        self.get.assert_not_called()

    def test_bulk_metadata_matches_by_id_and_notes_dependencies(self):
        def release(version, project, requires):
            f = file(self.old, version=version, project=project)
            return dict(id=version, project_id=project, loaders=["fabric"], game_versions=["26.3"],
                        files=[dict(primary=True, filename="test.jar", hashes=f["hashes"],
                                    size=f["fileSize"], url=f["downloads"][0])], dependencies=requires)

        deps = [dict(project_id="B", version_id="older", dependency_type="required"),
                dict(project_id="C", version_id=None, dependency_type="optional")]
        versions = [release("v2", "B", []), release("v1", "A", deps)]
        projects = [dict(id=p, slug=p.lower(), license={"id": "MIT"}) for p in ["A", "B"]]
        self.get.side_effect = [json.dumps(data).encode() for data in (versions, projects)]
        self.assertEqual(intake.main(["v1", "v2", "--jars", "local", "--out", "cache/one"]), 0)
        document = json.loads(Path("cache/one/intake.lock.json").read_bytes())
        self.assertEqual([r["project"] for r in document["releases"]], ["A", "B"])
        self.assertEqual(document["missing_dependencies"], [dict(source="A", project="B", version="older")])
        self.assertEqual(self.get.call_count, 2)
