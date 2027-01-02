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

    def test_typed_supplier_preserves_legacy_while_sealing_exact_source_and_payload(self):
        # Source shape observed in pinned Veggies Delight: garlic's fresh Item Properties.
        garlic = dict(id="veggiesdelight:garlic", path="veggiesdelight:garlic",
                      caller="sample/ModItems", factory="lambda$static$49",
                      descriptor="()Lnet/minecraft/world/item/Item;")
        other = dict(path="other", payload={"arguments": [1]})
        self.report["factories"] = [garlic, other]
        before = holdout.summarize(self.report)
        no_typed = holdout.summarize(self.report, include_typed=True)["typed_factory_operands"]
        self.assertEqual(no_typed["rows"], 0)
        enriched = dict(garlic, arguments=[{"descriptor": "Lnet/minecraft/world/item/Item$Properties;",
                                             "new": "net/minecraft/world/item/Item$Properties"}])
        self.report["factories"][0] = enriched
        self.assertEqual(holdout.summarize(self.report), before)
        proof = holdout.summarize(self.report, include_typed=True)["typed_factory_operands"]
        self.assertEqual(proof["rows"], 1)
        self.assertNotEqual(proof["sha256"], no_typed["sha256"])
        self.assertEqual(proof["sha256"], holdout.fingerprint([{"source": garlic, "arguments": enriched["arguments"]}]))
        self.report["factories"][0] = dict(enriched, arguments=[{"new": "sample/Other"}])
        self.assertEqual(holdout.summarize(self.report), before)
        self.assertNotEqual(holdout.summarize(self.report, include_typed=True)["typed_factory_operands"], proof)
        self.report["factories"][0] = dict(enriched, builder_operand={"calls": []})
        self.assertEqual(holdout.summarize(self.report), before)
        self.assertNotEqual(holdout.summarize(self.report, include_typed=True)["typed_factory_operands"], proof)
        self.report["factories"][1] = dict(other, payload={"arguments": [2]})
        self.assertNotEqual(holdout.summarize(self.report), before)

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
