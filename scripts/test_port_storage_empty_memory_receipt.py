"""Source-only controls for the fixed Storage hosted receipt. No build, launch or network."""
from __future__ import annotations

import hashlib
from pathlib import Path
import tempfile
import unittest
import zipfile

from storage_empty_memory_receipt import normalized_observations, verify_archive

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

        with self.assertRaises(ValueError):
            normalized_observations(raw + b"\n", transcript, SHA)
        with self.assertRaises(ValueError):
            normalized_observations(raw, transcript + transcript, SHA)
        for index, replacement in (
            (0, PACKAGE.replace(SHA.upper(), "B" * 64)),
            (2, "INFO command echo SS5779Before"),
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
