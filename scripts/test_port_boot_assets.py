"""Fresh server pack placeholder warnings retain evidence, not resource files."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_boot_assets as assets
import port_checks


class BootAssets(unittest.TestCase):
    def setUp(self):
        self.world = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.cache = self.world / "cache/moddedmc"
        self.cache.mkdir(parents=True)
        self.marker = b'{"all":"moddedmc:block/placeholder","secret":"do not export"}'

    def pack(self, files):
        raw = io.BytesIO()
        with zipfile.ZipFile(raw, "w", zipfile.ZIP_DEFLATED) as bundle:
            for path, data in files.items():
                bundle.writestr(path, data)
        digest = hashlib.sha1(raw.getvalue()).hexdigest()
        (self.cache / f"resource-pack-{digest}.zip").write_bytes(raw.getvalue())
        return digest

    def receipts(self, *served):
        expected = {"demo": "a" * 64}
        lines = []
        for hashes in served:
            lines += ["[mods] SHA256 " + expected["demo"] + " demo.mmc",
                      "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc",
                      "11:22:34  " + assets.WARNING]
            for digest in hashes:
                lines.append(f"11:22:35  INFO moddedmc: serving resource pack on port 25769 (SHA-1 {digest})")
        log = self.world / "server.log"
        log.write_text("\n".join(lines))
        boots = port_checks.boot_receipts(log)
        assets.annotate(self.world, boots)
        with self.assertRaisesRegex(ValueError, "boot 1, line 3: WARN moddedmc: some content"):
            port_checks.audit_boot(boots, expected)
        return [boot["placeholder_refs"] for boot in boots]

    def test_only_the_served_archive_is_scanned_once_and_output_is_bounded(self):
        self.pack({"assets/stale/model.json": self.marker})
        files = {f"assets/demo/models/block/pie_{i}.json": self.marker for i in range(15)}
        digest = self.pack({**files, assets.BUILTIN: self.marker, "assets/demo/art.png": self.marker,
                            "assets/demo/items/good.json": b'{"all":"demo:block/pie"}'})
        with patch.object(assets, "scan", wraps=assets.scan) as scan:
            first, second = self.receipts([digest], [digest])
        scan.assert_called_once_with(self.world, digest)
        self.assertEqual(first, second)
        self.assertEqual(first, dict(status="scanned", files=16, matches=15, examples=list(files)[:8]))
        self.assertNotIn("do not export", json.dumps(first))

    def test_missing_and_ambiguous_evidence_do_not_fall_back_to_the_only_cached_zip(self):
        digest = self.pack({"assets/demo/models/bad.json": self.marker})
        stale = "1" * 40
        first, second = self.receipts([], [digest, stale, digest])
        self.assertEqual(first, assets.unavailable("no served SHA-1 in log"))
        self.assertEqual(second, assets.unavailable("multiple served SHA-1s"))
        self.assertEqual(assets.scan(self.world, stale), assets.unavailable("served archive not present"))
        (self.cache / f"resource-pack-{digest}.zip").rename(self.cache / f"resource-pack-{stale}.zip")
        self.assertEqual(assets.scan(self.world, stale), assets.unavailable("served archive hash mismatch"))

    def test_invalid_or_large_members_are_not_reported_or_decompressed(self):
        digest = self.pack({"assets/demo/../private.json": self.marker})
        self.assertEqual(assets.scan(self.world, digest), assets.unavailable("invalid asset path"))
        normal = self.pack({"assets/demo/models/huge.json": b" " * 4096})
        with patch.object(zipfile.ZipFile, "read", side_effect=AssertionError):
            with patch.object(assets, "MAX_BYTES", 1024):
                self.assertEqual(assets.scan(self.world, normal), assets.unavailable("asset JSON exceeds limit"))
            with patch.object(assets.port_jar, "MAX_ENTRIES", 0):
                self.assertEqual(assets.scan(self.world, normal), assets.unavailable("archive entry limit"))
            with patch.object(assets, "MAX_BYTES", 10):
                self.assertEqual(assets.scan(self.world, normal), assets.unavailable("archive exceeds limit"))

    def test_zero_literal_matches_and_broken_archives_are_not_clean_boots(self):
        clean = self.pack({assets.BUILTIN: self.marker, "assets/demo/models/good.json": b"{}"})
        raw = b"not a zip"
        bad = hashlib.sha1(raw).hexdigest()
        (self.cache / f"resource-pack-{bad}.zip").write_bytes(raw)
        first, second = self.receipts([clean], [bad])
        self.assertEqual(first, dict(status="scanned", files=1, matches=0, examples=[]))
        self.assertEqual(second, assets.unavailable("unreadable served archive"))

    def test_each_boot_uses_its_own_digest_even_after_the_diagnostic_excerpt_fills(self):
        first = self.pack({"assets/demo/models/a.json": self.marker})
        second = self.pack({"assets/demo/items/b.json": self.marker})
        reports = self.receipts([first], [second])
        self.assertEqual([r["examples"] for r in reports],
                         [["assets/demo/models/a.json"], ["assets/demo/items/b.json"]])
        log = self.world / "server.log"
        prefix = "11:22:31  WARN earlier warning\n" * 9
        log.write_text(log.read_text().replace("11:22:34", prefix + "11:22:34"))
        boots = port_checks.boot_receipts(log)
        assets.annotate(self.world, boots)
        self.assertEqual([b["placeholder_refs"] for b in boots], reports)
        self.assertEqual([b["unexpected"] for b in boots], [10, 10])

    def test_no_warning_does_not_scan_and_linked_caches_are_not_followed(self):
        digest = self.pack({"assets/demo/models/a.json": self.marker})
        with patch.object(assets, "scan", side_effect=AssertionError):
            assets.annotate(self.world, [{"served_sha1": digest}])
        linked = self.world / "other"
        linked.mkdir()
        try:
            (linked / "cache").symlink_to(self.world / "cache", target_is_directory=True)
        except OSError:
            self.skipTest("creating links is not supported on this platform")
        self.assertEqual(assets.scan(linked, digest), assets.unavailable("unreadable served archive"))
