"""Synthetic only: no actual server, mod, Java installation or benchmark."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest

import pregen_receipt as receipt


class PregenReceiptTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name).resolve()
        self.plan = {
            "seed": -20261120, "dimension": "minecraft:overworld",
            "shape": "square", "center": [-16000, 32000], "radius": 1000,
            "pattern": "ring", "rate_limit": 0,
        }
        self.data = {
            "schema": 1,
            "machine": {
                "cpu": "Synthetic CPU", "os": "Synthetic OS", "architecture": "x86_64",
                "logical_cpus": 8, "physical_cores": 4, "ram_bytes": 16 * 1024**3,
                "cpu_ids": [0, 2, 4, 6], "conditions": "One simulated process at a time",
            },
            "selection": self.plan,
        }
        for role, binaries in receipt.BINARY_ROLES.items():
            native = role == "native"
            files = {}
            for name in sorted(binaries | receipt.REPORT_ROLES):
                path = self.root / role / name
                path.parent.mkdir(exist_ok=True)
                content = f"synthetic {role} {name}\n".encode()
                path.write_bytes(content)
                files[name] = {
                    "path": f"{role}/{name}", "bytes": len(content),
                    "sha256": hashlib.sha256(content).hexdigest(),
                }
            self.data[role] = {
                "game_version": "26.3", "chunky_version": "1.5.120",
                "observed_selection": deepcopy(self.plan), "cpu_ids": [0, 2, 4, 6],
                "worker_cap": 4 if native else 3,
                "fresh_world": True, "resumed": False, "clean_stop": True,
                "selected_saved_before": 0, "completed": 16129, "selected_full_after": 16129,
                "generation_ms": 26000 if native else 100000, "flush_ms": 1500,
                "generation_cpu_ms": 60000 if native else 300000,
                "generation_peak_rss_bytes": 500 * receipt.MIB, "files": files,
            }
        self.data["native"].update(app_commit="a" * 40, engine_commit="b" * 40, profile="pack")
        self.data["java"].update(java_version="25.0.5", fabric_version="0.20.1",
                                 heap_max_bytes=4 * 1024**3)

    def verify(self, data=None):
        return receipt.verify(self.data if data is None else data, self.root)

    def test_complete_metadata_and_exact_bytes_without_measurement_claim(self):
        before = {p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        result = self.verify()
        self.assertEqual(result["status"], "metadata_and_hashes_match")
        self.assertEqual(result["observations"], "caller_supplied_not_independently_verified")
        self.assertEqual(result["terrain_parity"], "not_checked")
        self.assertEqual(result["expected_selected_chunks"], 16129)
        self.assertAlmostEqual(result["measurements"]["native"]["chunks_per_second"], 16129 / 26)
        self.assertAlmostEqual(result["measurements"]["java"]["generation_cpu_percent_one_logical_cpu"],
                               300.0)
        self.assertEqual(result["measurements"]["native"]["flush_ms"], 1500)
        self.assertEqual(result["measurements"]["java"]["worker_cap"], 3)
        self.assertEqual(result["receipt"], self.data)
        self.assertEqual(before, {p: p.read_bytes() for p in before})

    def test_does_not_invent_missing_cpu_or_rss(self):
        for field in ("generation_cpu_ms", "generation_peak_rss_bytes"):
            bad = deepcopy(self.data)
            bad["java"][field] = None
            result = self.verify(bad)
            self.assertEqual(result["status"], "missing_cpu_or_rss")
            self.assertIsNone(result["measurements"]["java"][field])
            if field == "generation_cpu_ms":
                self.assertIsNone(result["measurements"]["java"]["generation_cpu_percent_one_logical_cpu"])

    def test_rounded_square_counts_and_invalid_selection(self):
        for radius, count in ((1, 9), (16, 9), (17, 25), (500, 4225), (1000, 16129)):
            self.assertEqual(receipt.selection(self.plan | {"radius": radius}), count)
        for field, value in (
            ("seed", True), ("seed", 2**63), ("dimension", "minecraft:the_nether"),
            ("shape", "circle"), ("center", [-0.5, 0]), ("center", [30_000_000, 0]),
            ("radius", 0), ("radius", 10000.0), ("radius", 10001),
            ("pattern", "csv"), ("rate_limit", 1),
        ):
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                receipt.selection(self.plan | {field: value})

    def test_mismatch_or_incomplete_runs_refuse(self):
        for field, value in (
            ("game_version", "26.2"), ("chunky_version", "1.5.66"),
            ("cpu_ids", [0, 2, 4]), ("worker_cap", 0),
            ("fresh_world", False), ("resumed", True), ("clean_stop", 1),
            ("selected_saved_before", 1), ("completed", 16128),
            ("selected_full_after", 16130), ("generation_ms", 0),
            ("flush_ms", None), ("generation_cpu_ms", 400005),
            ("generation_peak_rss_bytes", -1),
        ):
            bad = deepcopy(self.data)
            bad["java"][field] = value
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                self.verify(bad)
        for field, value in (("seed", 12345), ("center", [0, 0]), ("radius", 500)):
            bad = deepcopy(self.data)
            bad["java"]["observed_selection"][field] = value
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "observed selection"):
                self.verify(bad)
        bad = deepcopy(self.data)
        bad["native"]["app_commit"] = "abcdef"
        with self.assertRaises(ValueError):
            self.verify(bad)
        bad = deepcopy(self.data)
        bad["machine"]["cpu_ids"] = [0, 2, 2, 6]
        with self.assertRaises(ValueError):
            self.verify(bad)

    def test_actual_bytes_not_just_declared_digest(self):
        path = self.root / "java/chunky"
        original = path.read_bytes()
        path.write_bytes(b"x" * len(original))
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            self.verify()
        path.write_bytes(original + b"x")
        with self.assertRaisesRegex(ValueError, "size mismatch"):
            self.verify()
        path.write_bytes(original)
        self.assertEqual(self.verify()["status"], "metadata_and_hashes_match")
        path.unlink()
        with self.assertRaises(FileNotFoundError):
            self.verify()

    def test_plain_paths_and_duplicate_roles(self):
        for path in ("../outside", "/absolute", "C:/server", "native\\server", "native//server",
                     "native/../java/server", "native./server", "native/NUL.txt"):
            bad = deepcopy(self.data)
            bad["native"]["files"]["server"]["path"] = path
            with self.subTest(path=path), self.assertRaises(ValueError):
                self.verify(bad)
        bad = deepcopy(self.data)
        bad["java"]["files"]["console"] = bad["java"]["files"]["monitor"]
        with self.assertRaisesRegex(ValueError, "duplicate evidence file"):
            self.verify(bad)
        bad = deepcopy(self.data)
        del bad["java"]["files"]["coverage"]
        with self.assertRaises(ValueError):
            self.verify(bad)

    def test_linked_evidence_rejected_before_read(self):
        path = self.root / "java/chunky"
        target = self.root / "copy"
        target.write_bytes(path.read_bytes())
        path.unlink()
        try:
            path.symlink_to(target)
        except (OSError, NotImplementedError):
            self.skipTest("symbolic links unavailable")
        with self.assertRaisesRegex(ValueError, "not a redirect"):
            self.verify()

    def test_duplicate_json_and_size_refuse(self):
        path = self.root / "receipt.json"
        path.write_text('{"schema":1,"schema":1}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate JSON"):
            receipt.load_receipt(path)
        path.write_bytes(b" " * (receipt.MAX_RECEIPT + 1))
        with self.assertRaisesRegex(ValueError, "receipt size"):
            receipt.load_receipt(path)
        path.write_text(json.dumps(self.data), encoding="utf-8")
        self.assertEqual(self.verify(receipt.load_receipt(path))["status"], "metadata_and_hashes_match")


if __name__ == "__main__":
    unittest.main()
