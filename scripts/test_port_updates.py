"""Offline release pairs through the importer, using only synthetic jars."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from contextlib import chdir, redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_batch
import port_updates as updates


def jar(value):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as release:
        release.writestr("data/demo/tags/item/inputs.json", json.dumps({"values": [value]}))
    return data.getvalue()


def version(day, blob, *, loader="fabric", number=None):
    return {"id": f"id{day}", "version_type": "release", "status": "listed",
            "version_number": number or str(day), "date_published": f"2026-02-{day:02}T00:00:00Z",
            "loaders": [loader], "game_versions": ["26.3" if day == 1 else "1.21.1"],
            "files": [{"primary": True, "filename": "same.jar", "size": len(blob),
                       "hashes": {"sha512": hashlib.sha512(blob).hexdigest()},
                       "url": f"https://cdn.modrinth.com/demo/id{day}.jar"}]}


class Updates(unittest.TestCase):
    def setUp(self):
        self.enterContext(chdir(self.enterContext(tempfile.TemporaryDirectory())))
        self.cache = updates.progress.JARS
        self.cache.mkdir(parents=True)
        self.port = Path("mods/demo")
        self.port.mkdir(parents=True)
        (self.port / "Cargo.toml").touch()
        self.old, self.new = jar("minecraft:apple"), jar("minecraft:bread")
        self.catalog = [version(1, self.old), version(2, self.new, loader="neoforge")]
        self.manifest = Path("cache/pairs.json")

    def prepare(self, *extra, pin="id1", status=0):
        log = io.StringIO()
        args = ["--project", "demo", pin, "mods/demo", "--manifest", str(self.manifest), *extra]
        with patch.object(updates.progress, "project_versions", return_value=self.catalog), \
                redirect_stdout(log), redirect_stderr(log):
            self.assertEqual(updates.main(args), status, log.getvalue())
        return log.getvalue()

    def test_reused_filename_and_backport_produce_a_verified_importer_pair(self):
        original = self.cache / "same.jar"
        original.write_bytes(self.old)
        with patch.object(updates.progress, "get", return_value=self.new) as get:
            log = self.prepare("--fetch")
            get.assert_called_once_with(self.catalog[1]["files"][0]["url"], max_bytes=len(self.new))
            self.prepare()
            self.assertEqual(get.call_count, 1)
        self.assertIn("Review minecraft: 26.3 -> 1.21.1", log)
        self.assertIn("Review loaders: fabric -> neoforge", log)
        self.assertEqual(original.read_bytes(), self.old)
        result = port_batch.scan(json.loads(self.manifest.read_text()), set())
        self.assertEqual(result["releases"][0]["entries"], {"data": 1})

    def test_ambiguous_baseline_and_failed_verification_preserve_the_last_manifest(self):
        self.manifest.write_text("[]")
        self.catalog.append(version(3, self.old, number="1"))
        with patch.object(updates.progress, "get", return_value=b"x" * len(self.old)) as get:
            self.assertIn("id1, id3", self.prepare("--fetch", pin="1", status=1))
            self.assertIn("no matching SHA-512", self.prepare(status=1))
            get.assert_not_called()
            self.assertIn("failed size or SHA-512", self.prepare("--fetch", status=1))
        self.assertEqual(self.manifest.read_text(), "[]")
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_cached_pair_uses_exact_build_and_skips_an_unchanged_pin(self):
        Path("local").mkdir()
        Path("local/same.jar").write_bytes(self.new)
        (self.cache / "same.jar").write_bytes(self.old)
        with patch.object(updates.progress, "get") as get:
            self.prepare("--jars", "local")
            self.assertEqual(json.loads(self.manifest.read_text()), [
                {"port": "mods/demo", "against": "cache/port-jars/same.jar", "jar": "local/same.jar"}
            ])
            self.prepare("--fetch", pin="id2")
            get.assert_not_called()
        self.assertEqual(json.loads(self.manifest.read_text()), [])

    def test_short_report_reserves_the_limit_for_changes_and_lists_method_names(self):
        release = {"port": "mods/demo", "entries": {"class": 3, "nested": 1}, "methods": {
            "Unchanged.class": {"status": "normalized"},
            "First.class": {"status": "changed", "changed": ["tick()V"], "added": ["read(I)V"]},
            "Second.class": {"status": "added"},
        }}
        log = io.StringIO()
        with redirect_stdout(log):
            port_batch.review_methods(release, 1)
        self.assertIn("nested=1", log.getvalue())
        self.assertIn("First: +read ~tick", log.getvalue())
        self.assertNotIn("Unchanged", log.getvalue())
        self.assertIn("1 more", log.getvalue())

    def test_reject_non_cdn_downloads_and_paths_outside_cache(self):
        self.catalog[0]["files"][0]["url"] = "https://cdn.modrinth.com.example.org/a.jar"
        with patch.object(updates.progress, "get") as get:
            self.assertIn("expected the Modrinth CDN", self.prepare("--fetch", status=1))
            self.manifest = self.port / "stale.json"
            self.assertIn("under cache/", self.prepare("--fetch", status=1))
            get.assert_not_called()
        self.assertFalse(self.manifest.exists())


if __name__ == "__main__":
    unittest.main()
