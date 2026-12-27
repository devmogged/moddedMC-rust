"""Synthetic ELF headers and declared chunk digests; never run an artifact."""
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

import architecture_receipt as receipt
from pregen_receipt import load_receipt


def elf(machine, kind=3):
    header = bytearray(64)
    header[:7] = b"\x7fELF\x02\x01\x01"
    struct.pack_into("<HHI", header, 16, kind, machine, 1)
    struct.pack_into("<H", header, 52, 64)
    return bytes(header) + b"synthetic, not an executable"


class ArchitectureReceiptTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.plan = {"seed": -20261120, "dimension": "minecraft:overworld",
                     "chunks": [[-1, 0], [0, 0], [0, 1]]}
        self.data = {"schema": 1, "selection": self.plan}
        self.canonical = {
            "schema": 1, "format": receipt.FORMAT, "selection": deepcopy(self.plan),
            "chunks": [{"chunk": c, "status": "Full",
                        "blocks_sha256": f"{i:064x}", "biomes_sha256": "a" * 64}
                       for i, c in enumerate(self.plan["chunks"], 1)],
        }
        for arch, machine in receipt.MACHINES.items():
            self.data[arch] = {
                "target": f"{arch}-unknown-linux-gnu", "observed_host_architecture": arch,
                "game_version": "26.3",
                "build": {"app_commit": "a" * 40, "engine_commit": "b" * 40,
                          "rustc_commit": "c" * 40, "rustc_version": "1.100.1",
                          "profile": "pack", "features": ["fixture"],
                          "rustflags": ["-Dwarnings"], "target_cpu": "generic"},
                "observed_selection": deepcopy(self.plan), "fresh_world": True, "resumed": False,
                "selected_saved_before": 0, "clean_stop": True,
                "full_chunks": deepcopy(self.plan["chunks"]), "files": {},
            }
            self.write(arch, "server", elf(machine, 2 if arch == "x86_64" else 3))
            for name in receipt.SHARED_FILES:
                self.write(arch, name, f"shared synthetic {name}".encode())
            for name in receipt.REPORT_FILES - {"canonical_terrain"}:
                self.write(arch, name, f"synthetic {arch} {name}".encode())
            self.report(arch, self.canonical, indent=2 if arch == "x86_64" else None)

    def write(self, arch, name, data):
        path = self.root / arch / name
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(data)
        self.data[arch]["files"][name] = {
            "path": f"{arch}/{name}", "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
        }

    def report(self, arch, value, **kwargs):
        self.write(arch, "canonical_terrain", json.dumps(value, **kwargs).encode())

    def verify(self, data=None):
        return receipt.verify(self.data if data is None else data, self.root)

    def test_same_submitted_digests_not_raw_report_or_world_identity(self):
        before = {p: p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        self.assertNotEqual(self.data["x86_64"]["files"]["server"]["sha256"],
                            self.data["aarch64"]["files"]["server"]["sha256"])
        self.assertNotEqual(self.data["x86_64"]["files"]["canonical_terrain"]["sha256"],
                            self.data["aarch64"]["files"]["canonical_terrain"]["sha256"])
        result = self.verify()
        self.assertEqual(result["status"], "submitted_digests_match")
        self.assertEqual(result["file_identity"], "local_size_sha256_and_elf_header_checked")
        self.assertEqual(result["terrain_parity"], "not_independently_verified")
        self.assertEqual(result["observations"], "caller_supplied_not_independently_verified")
        self.assertEqual(result["compared_chunks"], 3)
        self.assertEqual(result["differences"], [])
        self.assertEqual(result["receipt"], self.data)
        self.assertEqual(before, {p: p.read_bytes() for p in before})

    def test_cli_exit_status_distinguishes_closed_stdout_from_digest_mismatch(self):
        metadata = self.root / "receipt.json"
        command = [sys.executable, "-E", "-B", str(Path(receipt.__file__).resolve()), str(metadata)]
        for different in (False, True):
            if different:
                changed = deepcopy(self.canonical)
                changed["chunks"][0]["blocks_sha256"] = "f" * 64
                self.report("aarch64", changed)
            metadata.write_text(json.dumps(self.data), encoding="utf-8")
            with self.subTest(different=different):
                normal = subprocess.run(command, capture_output=True, check=False, timeout=30)
                self.assertEqual(normal.returncode, int(different), normal.stderr)
                self.assertEqual(json.loads(normal.stdout)["status"],
                                 "submitted_digests_differ" if different else "submitted_digests_match")
                reader, writer = os.pipe()
                os.close(reader)
                try:
                    closed = subprocess.run(command, stdout=writer, stderr=subprocess.PIPE,
                                            check=False, timeout=30)
                finally:
                    os.close(writer)
                self.assertEqual(closed.returncode, 2, closed.stderr)

    def test_blocks_and_biomes_disagree_independently(self):
        changed = deepcopy(self.canonical)
        changed["chunks"][0]["blocks_sha256"] = "f" * 64
        changed["chunks"][2]["biomes_sha256"] = "b" * 64
        self.report("aarch64", changed)
        result = self.verify()
        self.assertEqual(result["status"], "submitted_digests_differ")
        self.assertEqual(result["differences"], [
            {"chunk": [-1, 0], "blocks_differ": True, "biomes_differ": False},
            {"chunk": [0, 1], "blocks_differ": False, "biomes_differ": True},
        ])

    def test_elf_headers_checked_even_with_correct_file_hash(self):
        original = elf(183)
        invalid = [
            elf(62), elf(183, 1), original[:63], b"MZ" + original[2:],
            original[:4] + b"\x01" + original[5:],
            original[:5] + b"\x02" + original[6:],
            original[:6] + b"\x00" + original[7:],
            original[:20] + b"\x00" * 4 + original[24:],
            original[:52] + b"\x00\x00" + original[54:],
        ]
        for data in invalid:
            with self.subTest(header=data[:64]), self.assertRaisesRegex(ValueError, "ELF64"):
                self.write("aarch64", "server", data)
                self.verify()

    def test_exact_build_inputs_and_architecture(self):
        for name, value in (
            ("app_commit", "d" * 40), ("engine_commit", "c" * 40),
            ("rustc_version", "1.101.0"), ("rustc_commit", "d" * 40),
            ("profile", "release"), ("features", ["other"]),
            ("rustflags", ["-Dwarnings", "-Copt-level=3"]),
            ("target_cpu", "native"),
        ):
            bad = deepcopy(self.data)
            bad["aarch64"]["build"][name] = value
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.verify(bad)
        for arch in receipt.MACHINES:
            bad = deepcopy(self.data)
            bad[arch]["build"]["rustflags"].append("-Ctarget-cpu=native")
            with self.assertRaisesRegex(ValueError, "architecture-specific"):
                self.verify(bad)
        for key, value in (("target", "x86_64-unknown-linux-gnu"),
                           ("observed_host_architecture", "x86_64")):
            bad = deepcopy(self.data)
            bad["aarch64"][key] = value
            with self.assertRaises(ValueError):
                self.verify(bad)
        for name in receipt.SHARED_FILES:
            original = (self.root / "aarch64" / name).read_bytes()
            self.write("aarch64", name, b"different exact bytes")
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, f"paired {name}"):
                self.verify()
            self.write("aarch64", name, original)

    def test_selection_coverage_and_lifecycle_must_match(self):
        for key, value in (("seed", True), ("seed", 1), ("dimension", "minecraft:the_nether"),
                           ("chunks", [[0, 0]]), ("chunks", [[-1, 0], [-1, 0]]),
                           ("chunks", [[2_000_000, 0]]), ("chunks", [[0, 1], [0, 0]])):
            bad = deepcopy(self.data)
            bad["aarch64"]["observed_selection"][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                self.verify(bad)
        for key, value in (("full_chunks", [[0, 0]]), ("clean_stop", False),
                           ("fresh_world", 1), ("resumed", True), ("game_version", "26.2"),
                           ("selected_saved_before", 1)):
            bad = deepcopy(self.data)
            bad["aarch64"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.verify(bad)
        with self.assertRaises(ValueError):
            receipt.chunks([[x, 0] for x in range(receipt.MAX_CHUNKS + 1)])

    def test_canonical_report_shape_and_coverage(self):
        for key, value in (("schema", True), ("format", "raw-mca-sha256"),
                           ("chunks", self.canonical["chunks"][:-1]),
                           ("chunks", list(reversed(self.canonical["chunks"])))):
            bad = deepcopy(self.canonical)
            bad[key] = value
            self.report("aarch64", bad)
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.verify()
        for key, value in (("status", "Features"), ("chunk", [False, 0]),
                           ("blocks_sha256", "f" * 63), ("biomes_sha256", None)):
            bad = deepcopy(self.canonical)
            bad["chunks"][0][key] = value
            self.report("aarch64", bad)
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.verify()
        bad = deepcopy(self.canonical)
        bad["selection"]["seed"] = 12345
        self.report("aarch64", bad)
        with self.assertRaisesRegex(ValueError, "selection differs"):
            self.verify()
        duplicate = json.dumps(self.canonical).replace('"schema": 1', '"schema": 1, "schema": 1')
        self.write("aarch64", "canonical_terrain", duplicate.encode())
        with self.assertRaisesRegex(ValueError, "duplicate JSON"):
            self.verify()
        self.write("aarch64", "canonical_terrain", b" " * (receipt.MAX_CHUNK_REPORT + 1))
        with self.assertRaises(ValueError):
            self.verify()

    def test_bytes_paths_and_opaque_evidence_are_required(self):
        path = self.root / "aarch64/server"
        path.write_bytes(elf(183)[:-1] + b"X")
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            self.verify()
        self.write("aarch64", "server", elf(183))
        for path in ("../outside", "aarch64/../x86_64/server", "aarch64/NUL", "/absolute", "C:/server"):
            bad = deepcopy(self.data)
            bad["aarch64"]["files"]["server"]["path"] = path
            with self.subTest(path=path), self.assertRaises(ValueError):
                self.verify(bad)
        bad = deepcopy(self.data)
        bad["aarch64"]["files"]["build_log"] = bad["aarch64"]["files"]["runtime_log"]
        with self.assertRaisesRegex(ValueError, "duplicate evidence file"):
            self.verify(bad)
        bad = deepcopy(self.data)
        del bad["aarch64"]["files"]["coverage"]
        with self.assertRaises(ValueError):
            self.verify(bad)
        (self.root / "aarch64/coverage").unlink()
        with self.assertRaises(FileNotFoundError):
            self.verify()

    def test_symlink_and_receipt_duplicate_keys_refused(self):
        path = self.root / "aarch64/server"
        target = self.root / "copy"
        target.write_bytes(path.read_bytes())
        path.unlink()
        try:
            path.symlink_to(target)
        except (OSError, NotImplementedError):
            self.skipTest("symbolic links unavailable")
        with self.assertRaisesRegex(ValueError, "not a redirect"):
            self.verify()
        metadata = self.root / "receipt.json"
        metadata.write_text('{"schema":1,"schema":1}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate JSON"):
            load_receipt(metadata)


if __name__ == "__main__":
    unittest.main()
