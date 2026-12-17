"""The holdout compares evidence, not just counts, and reads only pinned archives."""

import hashlib
import io
import json
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_factory_holdout as holdout


class FactoryHoldout(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        data = b"fixture"
        sha = hashlib.sha512(data).hexdigest()
        self.jar = self.root / (sha + ".jar")
        self.jar.write_bytes(data)
        self.pinned = dict(slug="demo", sha512=sha, size=len(data))
        self.lock = dict(format=1, releases=[self.pinned])
        self.report = dict(sha256=hashlib.sha256(data).hexdigest(), factories=[dict(path="direct")],
                           variant_families=[dict(result={"flow": "new"}, variants=[{"id": "demo:kept"}])])

    def test_same_counts_do_not_hide_changed_provenance(self):
        lock, prior = self.root / "lock.json", self.root / "expected.json"
        lock.write_text(json.dumps(self.lock))
        with patch.object(holdout.port_factories, "scan", return_value=(self.report, {})) as scan:
            snapshot = holdout.replay(self.lock, self.root)
            scan.assert_called_once_with(self.jar, digest=self.report["sha256"])
            prior.write_text(json.dumps(snapshot))
            args = [str(lock), "--jars", str(self.root), "--expect", str(prior)]
            output, errors = io.StringIO(), io.StringIO()
            with redirect_stdout(output), redirect_stderr(errors):
                self.assertEqual(holdout.main(args), 0)
                self.report["variant_families"][0]["variants"][0]["id"] = "demo:replacement"
                self.assertEqual(holdout.main(args), 1)
            self.assertIn("Factory evidence drift: demo", errors.getvalue())

    def test_refuse_unpinned_bytes_duplicate_keys_and_wrong_sizes(self):
        with patch.object(holdout.port_factories, "scan") as scan:
            self.jar.write_bytes(b"forgery")
            with self.assertRaisesRegex(ValueError, "digest"):
                holdout.replay(self.lock, self.root)
            self.jar.write_bytes(b"extra bytes")
            with self.assertRaisesRegex(ValueError, "size"):
                holdout.replay(self.lock, self.root)
            with self.assertRaisesRegex(ValueError, "invalid or repeated"):
                holdout.replay(dict(format=1, releases=[dict(self.pinned, slug="../demo")]), self.root)
            scan.assert_not_called()
