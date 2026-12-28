"""Source-only controls for the fixed Storage hosted receipt. No build, launch or network."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest
import zipfile

from storage_empty_memory_receipt import (
    digest_file, fixed_identity, normalized_observations, prepared_identity, verify_archive,
)

SHA = "a" * 64
BOOT1 = "[scenario] packaged-assets-only=1 boot=1"
BOOT2 = "[scenario] packaged-assets-only=1 boot=2"
STOP = "[scenario] normal-stop exit-code=0"
PACKAGE = f"[mods] SHA256 {SHA.upper()} sophisticated-storage.mmc"


def evidence(lines):
    raw = ("\n".join(lines) + "\n").encode()
    digest = hashlib.sha256(raw).hexdigest()
    transcript = (
        "[scenario] packaged-assets-only: 2 complete normal boots, "
        f"0 local asset JAR admission/failure lines, log SHA256={digest.upper()}\n"
    ).encode()
    return raw, transcript


class StorageEmptyMemoryReceiptTest(unittest.TestCase):
    def test_bound_receipt_phases_and_package_hashes(self):
        lines = [
            PACKAGE, BOOT1, "INFO [Server] SS5779Before", "INFO [Server] SS5779After", STOP,
            PACKAGE, BOOT2, "INFO [Server] SS5779Cold", STOP,
        ]
        raw, transcript = evidence(lines)
        observed = normalized_observations(raw, transcript, SHA)
        self.assertEqual(observed["packaged_normal_boots"], 2)
        self.assertEqual(observed["raw_log_sha256"], hashlib.sha256(raw).hexdigest())
        self.assertEqual(observed["phase_markers"], ["SS5779Before", "SS5779After", "SS5779Cold"])

        # A successful await-cmd may have retried a read-only marker before
        # observing it. Its whole occurrence cluster must belong to that phase.
        repeated = lines[:3] + [lines[2]] + lines[3:]
        self.assertEqual(normalized_observations(*evidence(repeated), SHA)["packaged_normal_boots"], 2)
        with self.assertRaises(ValueError):
            normalized_observations(raw + b"\n", transcript, SHA)
        with self.assertRaises(ValueError):
            normalized_observations(raw, transcript + transcript, SHA)
        for index, replacement in (
            (0, PACKAGE.replace(SHA.upper(), "B" * 64)),
            (2, "INFO command echo SS5779Before"),
            (2, "INFO x[Server] SS5779Before"),
            (3, "INFO [Server] ss5779after"),
            (4, "[scenario] normal-stop exit-code=1"),
            (6, BOOT1),
            (7, "INFO [Server] SS5779Cold extra"),
        ):
            with self.subTest(index=index), self.assertRaises(ValueError):
                altered = lines.copy()
                altered[index] = replacement
                normalized_observations(*evidence(altered), SHA)
        with self.assertRaises(ValueError):
            altered = lines.copy()
            altered[3], altered[7] = altered[7], altered[3]
            normalized_observations(*evidence(altered), SHA)
        for altered in (
            lines[:7] + [lines[2]] + lines[7:],
            lines[:1] + [lines[5]] + lines[1:5] + lines[6:],
            lines[:1] + [PACKAGE.replace("sophisticated-storage.mmc", "unexpected.mmc")] + lines[1:],
        ):
            with self.assertRaises(ValueError):
                normalized_observations(*evidence(altered), SHA)

    def test_prepared_report_is_reconstructed_from_fixed_fields(self):
        report = {
            **fixed_identity(),
            "status": "prepared-not-run",
            "stock_build_dependency_sha1": "b" * 40,
            "server_sha256": SHA,
            "bot_sha256": SHA,
            "library_sha256": SHA,
            "package_sha256": SHA,
        }
        encoded = json.dumps(report).encode()
        expected = {key: value for key, value in report.items() if key != "status"}
        self.assertEqual(prepared_identity(encoded), expected)
        for replacement in (
            {"arbitrary": "synthetic unexpected field"},
            {"engine_gitlink": "0" * 40},
            {"package_sha256": "not a digest"},
            {"json_resource_count": "759"},
            {"status": "passed"},
        ):
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                prepared_identity(json.dumps({**report, **replacement}).encode())
        with self.assertRaises(ValueError):
            prepared_identity(encoded[:-1] + b', "status":"prepared-not-run"}')

    def test_regular_cargo_output_link_is_not_staged_package_authority(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            built = root / "built"
            artifact = root / "artifact"
            built.write_bytes(b"synthetic build identity")
            try:
                os.link(built, artifact)
            except OSError:
                self.skipTest("hardlinks unavailable")
            self.assertEqual(digest_file(artifact), hashlib.sha256(built.read_bytes()).hexdigest())
            with self.assertRaises(ValueError):
                digest_file(artifact, single_link=True)

    def test_packaged_members_are_exact_owned_bytes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            library = root / "library"
            resource = root / "resource.json"
            package = root / "storage.mmc"
            library.write_bytes(b"synthetic library identity")
            resource.write_bytes(b'{"synthetic":true}')
            name = "data/example/recipe/example.json"
            manifest = b'{"id":"sophisticated-storage","version":"0.1.0","abi":1}'

            def pack(extra=None, contents=None, library_bytes=None):
                with zipfile.ZipFile(package, "w") as archive:
                    archive.writestr("mod.json", manifest)
                    archive.writestr("linux-x86_64.so", library.read_bytes() if library_bytes is None else library_bytes)
                    archive.writestr(name, resource.read_bytes() if contents is None else contents)
                    if extra is not None:
                        archive.writestr(extra, b"unrelated fixture")

            pack()
            self.assertEqual(verify_archive(package, library, {name: resource}), hashlib.sha256(package.read_bytes()).hexdigest())
            for kwargs in (
                {"extra": "unexpected.txt"}, {"contents": b"{}"}, {"library_bytes": b"other"},
            ):
                with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                    pack(**kwargs)
                    verify_archive(package, library, {name: resource})


if __name__ == "__main__":
    unittest.main()
