import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile
from types import SimpleNamespace

from port_blocks import models
from port_model_variants import audit_jar, audit_state

A, B = "test:block/a", "test:block/b"
KEY = "test:stone"
ROOT = Path(__file__).resolve().parents[1]
CREATE = ROOT / "cache/create-1.21.1-6.0.10.jar"
EXPECTED_SHA = "ef87fe5709f1ba1f5b8bb20a2925b5afb4669e178fd6d8bf10c167759eefe37a"


def raw(entry):
    return json.dumps({"variants": {"": entry}}).encode()


class VariantTests(unittest.TestCase):
    def setUp(self):
        self.reg = SimpleNamespace(block_models={A, B}, states={})

    def audit(self, entry):
        return audit_state(self.reg, raw(entry), KEY)[0]

    def test_order_defaults_and_presentation(self):
        left = dict(model=B, weight=3, x=270, y=90, uvlock=True)
        right = dict(model=A)
        row = self.audit([left, right])
        self.assertEqual(row["classification"], "weighted-review-only")
        self.assertEqual(row["choices"], [
            dict(model=B, x=270, y=90, uvlock=True, weight=3),
            dict(model=A, x=0, y=0, uvlock=False, weight=1),
        ])
        self.assertEqual(self.audit([right, left])["choices"], list(reversed(row["choices"])))
        self.assertNotEqual(self.audit([dict(left, weight=2), right]), row)
        self.assertNotEqual(self.audit([dict(left, uvlock=False), right]), row)

    def test_production_reader_still_accepts_same_singletons_and_rejects_arrays(self):
        for entry in (dict(model=A, y=90), [dict(model=A, y=90)]):
            self.reg.states[KEY] = raw(entry)
            self.assertEqual(models(self.reg, KEY, "cube"), [["", A, 0, 90]])
            self.assertEqual(self.audit(entry)["classification"], "singleton-observed")
        weighted = [dict(model=A), dict(model=B)]
        self.reg.states[KEY] = raw(weighted)
        with self.assertRaisesRegex(ValueError, "weighted model"):
            models(self.reg, KEY, "cube")
        self.assertEqual(self.audit(weighted)["classification"], "weighted-review-only")

    def test_rejects_malformed_or_unresolved_choices(self):
        for entry in ([], [None], [dict(model=A, weight=True)], [dict(model=A, weight=0)],
                      [dict(model=A, weight=-1)], [dict(model=B, weight=1.0)],
                      [dict(model=A, weight=2**31 - 1), dict(model=B)], [dict(model=A, uvlock=1)],
                      [dict(model=A, x=45)], [dict(model=A, bad=True)], [dict(model="test:block/missing")]):
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                self.audit(entry)
        for payload in (b'{"variants":{}}', b'{"multipart":[]}',
                        b'{"variants":{"":{"model":"test:block/a","weight":1,"weight":2}}}'):
            with self.subTest(payload=payload), self.assertRaises(ValueError):
                audit_state(self.reg, payload, KEY)

    def test_cli_emits_only_review_evidence_and_rejects_missing_or_malformed(self):
        with tempfile.TemporaryDirectory() as tmp:
            jar_path = Path(tmp) / "synthetic.jar"
            with ZipFile(jar_path, "w") as jar:
                jar.writestr("assets/test/blockstates/stone.json", raw([dict(model=B, weight=3), dict(model=A)]))
                jar.writestr("assets/test/blockstates/broken.json", raw([dict(model=A, weight=True)]))
                jar.writestr("assets/test/models/block/a.json", "{}")
                jar.writestr("assets/test/models/block/b.json", "{}")
            digest = hashlib.sha256(jar_path.read_bytes()).digest()
            command = [sys.executable, "-B", str(ROOT / "scripts/port_model_variants.py"), str(jar_path)]
            first = subprocess.run(command + [KEY], cwd=tmp, capture_output=True, text=True, check=True)
            second = subprocess.run(command + [KEY], cwd=tmp, capture_output=True, text=True, check=True)
            self.assertEqual(first.stdout, second.stdout)
            row, = json.loads(first.stdout)[KEY]
            self.assertEqual(row["classification"], "weighted-review-only")
            self.assertEqual([(choice["model"], choice["weight"]) for choice in row["choices"]], [(B, 3), (A, 1)])
            for key, error in (("test:missing", "missing blockstates"), ("test:broken", "invalid or overflowing model weight")):
                with self.subTest(key=key):
                    result = subprocess.run(command + [KEY, key], cwd=tmp, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(error, result.stderr)
                    self.assertEqual(result.stdout, "")
            self.assertEqual(list(Path(tmp).iterdir()), [jar_path])
            self.assertEqual(hashlib.sha256(jar_path.read_bytes()).digest(), digest)

    @unittest.skipUnless(CREATE.is_file(), "exact Create 6.0.10 release is not cached")
    def test_exact_create_release(self):
        self.assertEqual(hashlib.sha256(CREATE.read_bytes()).hexdigest(), EXPECTED_SHA)
        weighted = "asurine crimsite ochrum veridium".split()
        singletons = "limestone scoria scorchia".split()
        evidence = audit_jar(CREATE, [f"create:{name}" for name in weighted + singletons])
        for name in weighted:
            row, = evidence[f"create:{name}"]
            self.assertEqual(row["properties"], "")
            self.assertEqual(row["classification"], "weighted-review-only")
            self.assertEqual(row["choices"], [
                dict(model=f"create:block/{name}_natural_{i}", x=0, y=0, uvlock=False, weight=1)
                for i in range(4)
            ])
        for name in singletons:
            row, = evidence[f"create:{name}"]
            self.assertEqual(row["classification"], "singleton-observed")
            self.assertEqual(row["choices"], [dict(model=f"create:block/{name}", x=0, y=0, uvlock=False, weight=1)])


if __name__ == "__main__":
    unittest.main()
