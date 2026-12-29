"""Offline cache contract for the state-ID audit's pinned archive inventory."""

from contextlib import redirect_stdout
import errno
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile


SCRIPT = Path(__file__).with_name("state-id-audit.py")
SPEC = importlib.util.spec_from_file_location("state_id_audit", SCRIPT)
AUDIT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(AUDIT)


class StateIdAuditCacheTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.jar = self.cache / "demo-7.jar"
        fixture = io.BytesIO()
        with ZipFile(fixture, "w") as source:
            source.writestr("assets/demo/blockstates/block.json", json.dumps({
                "variants": {"facing=north": {}, "facing=south": {}},
            }))
        self.pinned = fixture.getvalue()
        docs = self.root / "docs"
        docs.mkdir()
        (docs / "STATE-IDS-INVENTORY.json").write_text(json.dumps([{
            "name": "Fixture", "id": "demo", "version_id": "CF 7",
            "url": "https://example.invalid/fixture.jar",
            "sha1": hashlib.sha1(self.pinned).hexdigest(),
            "blocks": 1, "estimate": 2,
        }]), encoding="utf-8")

    def audit(self, *arguments, response=None):
        output = io.StringIO()
        if isinstance(response, bytes):
            response = io.BytesIO(response)
        kwargs = ({"return_value": response} if response is not None else
                  {"side_effect": AssertionError("network unexpectedly requested")})
        with (
            patch.object(AUDIT, "__file__", str(self.root / "scripts" / SCRIPT.name)),
            patch.object(sys, "argv", [SCRIPT.name, "--cache", str(self.cache), *arguments]),
            patch.object(AUDIT.urllib.request, "urlopen", **kwargs),
            redirect_stdout(output),
        ):
            AUDIT.main()
        return output.getvalue()

    def test_existing_verified_cache_is_reused_even_in_download_mode(self):
        self.jar.write_bytes(self.pinned)
        self.assertIn("1 blockstate files, 2 visible combinations", self.audit("--download"))
        self.assertEqual(self.jar.read_bytes(), self.pinned)
        self.assertEqual(list(self.cache.iterdir()), [self.jar])

    def test_estimate_uses_verified_snapshot_even_if_cache_path_changes(self):
        self.jar.write_bytes(self.pinned)
        # Keep the direct path API usable for callers that estimate a file.
        self.assertEqual(AUDIT.estimate(self.jar), (1, 2))

        fixture = io.BytesIO()
        with ZipFile(fixture, "w") as replacement:
            replacement.writestr("assets/demo/blockstates/block.json", '{"variants":{"":{}}}')
        other_bytes = fixture.getvalue()
        self.assertNotEqual(other_bytes, self.pinned)
        real_estimate = AUDIT.estimate

        def replace_then_estimate(source):
            # Simulate another writer changing the disposable path at the
            # exact boundary after hash verification and before ZIP parsing.
            self.jar.write_bytes(other_bytes)
            return real_estimate(source)

        with patch.object(AUDIT, "estimate", side_effect=replace_then_estimate) as estimate:
            self.assertIn("1 blockstate files, 2 visible combinations", self.audit())
            estimate.assert_called_once()
        self.assertEqual(self.jar.read_bytes(), other_bytes)
        self.assertEqual(AUDIT.estimate(self.jar), (1, 1))

        # The prior result was about its verified snapshot, not a freshly
        # checked path. A later audit must reject the changed cache without
        # reopening it as a ZIP or replacing it, even in download mode.
        with (
            patch.object(AUDIT, "estimate", side_effect=AssertionError("unverified bytes parsed")),
            self.assertRaisesRegex(ValueError, "Checksum mismatch"),
        ):
            self.audit("--download")
        self.assertEqual(self.jar.read_bytes(), other_bytes)

    def test_bad_existing_cache_is_rejected_but_not_replaced(self):
        invalid = b"previous bad cache"
        self.jar.write_bytes(invalid)
        with self.assertRaisesRegex(ValueError, "Checksum mismatch"):
            self.audit("--download")
        self.assertEqual(self.jar.read_bytes(), invalid)
        self.assertEqual(list(self.cache.iterdir()), [self.jar])

    def test_offline_missing_entries_stay_missing(self):
        with self.assertRaises(FileNotFoundError):
            self.audit()
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_mismatched_download_leaves_no_entry_and_can_retry(self):
        with self.assertRaisesRegex(ValueError, "Checksum mismatch"):
            self.audit("--download", response=b"wrong release response")
        self.assertEqual(list(self.cache.iterdir()), [])
        self.assertIn("1 blockstate files, 2 visible combinations",
                      self.audit("--download", response=self.pinned))
        self.assertEqual(self.jar.read_bytes(), self.pinned)
        self.assertEqual(list(self.cache.iterdir()), [self.jar])

    def test_interrupted_stream_leaves_no_temporary_or_final_archive(self):
        class Interrupted(io.BytesIO):
            def read(self, size=-1):
                if self.tell():
                    raise OSError("fixture read stopped")
                return super().read(1)

        with self.assertRaisesRegex(OSError, "fixture read stopped"):
            self.audit("--download", response=Interrupted(self.pinned))
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_entry_appearing_during_download_is_checked_without_replacement(self):
        jar = self.jar

        class ExistingEntry(io.BytesIO):
            def read(self, size=-1):
                if not self.tell():
                    jar.write_bytes(b"another existing invalid entry")
                return super().read(size)

        with self.assertRaisesRegex(ValueError, "Checksum mismatch"):
            self.audit("--download", response=ExistingEntry(self.pinned))
        self.assertEqual(jar.read_bytes(), b"another existing invalid entry")
        self.assertEqual(list(self.cache.iterdir()), [self.jar])

    def test_entry_appearing_at_publication_is_checked_without_replacement(self):
        existing = b"invalid entry published immediately before the filesystem operation"
        real_link = os.link
        real_replace = Path.replace

        def put_before_link(source, destination, **kwargs):
            Path(destination).write_bytes(existing)
            return real_link(source, destination, **kwargs)

        def put_before_replace(source, destination):
            Path(destination).write_bytes(existing)
            return real_replace(source, destination)

        with (
            patch.object(os, "link", side_effect=put_before_link),
            patch.object(Path, "replace", autospec=True, side_effect=put_before_replace),
            self.assertRaisesRegex(ValueError, "Checksum mismatch"),
        ):
            self.audit("--download", response=self.pinned)
        self.assertEqual(self.jar.read_bytes(), existing)
        self.assertEqual(list(self.cache.iterdir()), [self.jar])

    def test_unsupported_no_replace_publication_fails_without_publishing(self):
        with (
            patch.object(os, "link", side_effect=OSError(errno.EOPNOTSUPP, "no hard links")),
            patch.object(Path, "replace", side_effect=AssertionError("must not fall back to replace")),
            self.assertRaisesRegex(OSError, "without replacing"),
        ):
            self.audit("--download", response=self.pinned)
        self.assertEqual(list(self.cache.iterdir()), [])
