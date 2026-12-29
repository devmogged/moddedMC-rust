"""No installer, network request, actual release, or real profile is used."""
import copy
import gzip
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from rehearsal_candidate import plain_file, stage_runtime_fixture


TAG = "v0.2.0-rc.1"
BASE = f"https://github.com/devmogged/moddedMC-rust/releases/download/{TAG}"
LOOPBACK = "http://127.0.0.1:25601"


class RuntimeFixtureTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.source = self.root / "candidate"
        self.dest = self.root / "runtime"
        self.source.mkdir()
        self.dest.mkdir()
        self.receipt = self.root / "receipt.json"
        self.source_assets = {}
        entries = []
        for role in ("server", "agent"):
            name = f"moddedmc-{role}-windows-x86_64.exe"
            raw = (role + " fixture executable").encode()
            gz = gzip.compress(raw, mtime=0)
            self.write(name, raw)
            self.write(name + ".gz", gz)
            entries.append({"role": role, "target": "windows-x86_64", "url": f"{BASE}/{name}",
                            "sha256": hashlib.sha256(raw).hexdigest(), "size": len(raw),
                            "gz_url": f"{BASE}/{name}.gz", "gz_size": len(gz)})
        patch_name = "moddedmc-agent-windows-x86_64.exe." + "1" * 12 + ".zst"
        delta = b"synthetic delta bytes"
        self.write(patch_name, delta)
        entries[1]["patches"] = [{"from_sha256": "1" * 64, "url": f"{BASE}/{patch_name}", "size": len(delta)}]
        self.manifest = {"version": TAG, "files": entries}
        self.write_manifest()

    def write(self, name, data):
        path = self.source / name
        path.write_bytes(data)
        self.source_assets[name] = data

    def write_manifest(self):
        (self.source / "runtime.json").write_bytes(json.dumps(self.manifest, separators=(",", ":")).encode())

    def stage(self, tag=TAG, port=25601):
        return stage_runtime_fixture(self.source, self.dest, tag, port, self.receipt)

    def refused_without_writes(self, reason, **args):
        with self.assertRaisesRegex((ValueError, KeyError, TypeError, OSError, EOFError), reason):
            self.stage(**args)
        self.assertEqual(list(self.dest.iterdir()), [])
        self.assertFalse(self.receipt.exists())

    def test_exact_tag_bytes_gzip_and_only_urls_rewritten(self):
        before = (self.source / "runtime.json").read_bytes()
        receipt = self.stage()
        self.assertEqual(receipt["tag"], TAG)
        self.assertEqual(receipt["source_manifest_sha256"], hashlib.sha256(before).hexdigest())
        self.assertEqual((self.source / "runtime.json").read_bytes(), before)
        rewritten = (self.dest / "runtime.json").read_bytes()
        self.assertEqual(receipt["loopback_manifest_sha256"], hashlib.sha256(rewritten).hexdigest())
        local = json.loads(rewritten)
        expected = copy.deepcopy(self.manifest)
        for entry in expected["files"]:
            for field in ("url", "gz_url"):
                entry[field] = entry[field].replace(BASE, LOOPBACK)
            for delta in entry.get("patches", []):
                delta["url"] = delta["url"].replace(BASE, LOOPBACK)
        self.assertEqual(local, expected)
        self.assertEqual(set(path.name for path in self.dest.iterdir()), {"runtime.json", *self.source_assets})
        for asset in receipt["assets"]:
            name = asset["file"]
            self.assertEqual((self.source / name).read_bytes(), self.source_assets[name])
            self.assertEqual((self.dest / name).read_bytes(), self.source_assets[name])
            self.assertEqual(asset["sha256"], hashlib.sha256(self.source_assets[name]).hexdigest())
            self.assertEqual(asset["size"], len(self.source_assets[name]))
        self.assertFalse(receipt["delta_reconstruction_tested"])
        self.assertEqual(json.loads(self.receipt.read_text()), receipt)

    def test_wrong_tag(self):
        self.refused_without_writes("requested tag/schema", tag="v0.1.0")

    def test_invalid_loopback_port(self):
        self.refused_without_writes("port", port=0)

    def test_wrong_original_url(self):
        self.manifest["files"][0]["gz_url"] = "https://other.example/foreign.gz"
        self.write_manifest()
        self.refused_without_writes("Unexpected candidate download URL")

    def test_wrong_target(self):
        self.manifest["files"][0]["target"] = "linux-x86_64"
        self.write_manifest()
        self.refused_without_writes("Wrong candidate runtime target")

    def test_duplicate_manifest_key(self):
        (self.source / "runtime.json").write_text('{"version":"v0.1.0","version":"v0.2.0-rc.1","files":[]}')
        self.refused_without_writes("Duplicate runtime manifest key")

    def test_missing_gzip(self):
        (self.source / "moddedmc-server-windows-x86_64.exe.gz").unlink()
        self.refused_without_writes("Missing or linked candidate asset")

    def test_raw_wrong_size(self):
        self.manifest["files"][0]["size"] += 1
        self.write_manifest()
        self.refused_without_writes("Candidate size mismatch")

    def test_raw_wrong_digest_at_same_size(self):
        name = "moddedmc-agent-windows-x86_64.exe"
        self.write(name, b"x" * len(self.source_assets[name]))
        self.refused_without_writes("Candidate digest mismatch")

    def test_valid_gzip_wrong_executable(self):
        name = "moddedmc-server-windows-x86_64.exe.gz"
        bad = gzip.compress(b"wrong", mtime=0)
        self.write(name, bad)
        self.manifest["files"][0]["gz_size"] = len(bad)
        self.write_manifest()
        self.refused_without_writes("Candidate gzip does not reproduce")

    def test_gzip_bomb_bounded_to_manifest_size(self):
        name = "moddedmc-server-windows-x86_64.exe.gz"
        oversized = gzip.compress(b"x" * 1024 * 1024, mtime=0)
        self.write(name, oversized)
        self.manifest["files"][0]["gz_size"] = len(oversized)
        self.write_manifest()
        self.refused_without_writes("Compressed runtime exceeds declared size")

    def test_invalid_patch_url(self):
        self.manifest["files"][1]["patches"][0]["url"] = f"{BASE}/different.zst"
        self.write_manifest()
        self.refused_without_writes("Unexpected delta URL")

    def test_unknown_download_field_refused(self):
        self.manifest["files"][0]["future_url"] = "https://other.example/file"
        self.write_manifest()
        self.refused_without_writes("Unsupported runtime fields")

    def test_existing_destination_refused_without_overwrite(self):
        file = self.dest / "existing"
        file.write_bytes(b"do not touch")
        with self.assertRaisesRegex(ValueError, "fresh empty directory"):
            self.stage()
        self.assertEqual(file.read_bytes(), b"do not touch")
        self.assertFalse(self.receipt.exists())

    def test_source_change_during_copy_never_writes_receipt(self):
        name = 'moddedmc-server-windows-x86_64.exe'
        accesses = 0

        def corrupt_copy(directory, requested):
            nonlocal accesses
            path = plain_file(directory, requested)
            if requested == name:
                accesses += 1
                if accesses == 2:
                    path.write_bytes(b'x' * len(self.source_assets[name]))
            return path

        with patch("rehearsal_candidate.plain_file", side_effect=corrupt_copy):
            with self.assertRaisesRegex(ValueError, "changed while staging"):
                self.stage()
        self.assertFalse(self.receipt.exists())
        self.assertFalse((self.dest / "runtime.json").exists())

    def test_growing_candidate_is_not_copied_beyond_declared_size(self):
        name = "moddedmc-server-windows-x86_64.exe"
        accesses = 0

        def grow_copy(directory, requested):
            nonlocal accesses
            path = plain_file(directory, requested)
            if requested == name:
                accesses += 1
                if accesses == 2:
                    path.write_bytes(self.source_assets[name] + b"extra bytes")
            return path

        with patch("rehearsal_candidate.plain_file", side_effect=grow_copy):
            with self.assertRaisesRegex(ValueError, "changed while staging"):
                self.stage()
        self.assertEqual((self.dest / name).stat().st_size, len(self.source_assets[name]))
        self.assertFalse(self.receipt.exists())

    def test_receipt_cannot_overwrite_existing_file(self):
        self.receipt.write_bytes(b"prior receipt")
        with self.assertRaisesRegex(ValueError, "new file beside"):
            self.stage()
        self.assertEqual(self.receipt.read_bytes(), b"prior receipt")
        self.assertEqual(list(self.dest.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
