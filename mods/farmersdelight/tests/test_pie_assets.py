"""Exercise the served-pie checks without a downloaded mod, client or game assets."""

import hashlib
from io import BytesIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from stage_release_assets import (PIES, PORT, PREFIX, SUFFIXES, TEXTURES, bundled,
                                  preflight, read_release, require_members, stage, verify)


class PieAssetsTest(unittest.TestCase):
    def setUp(self):
        self.files = {name: face.encode() for face, name in TEXTURES.items()}
        self.models = {
            PREFIX + f"models/block/{pie}{suffix}.json":
                {face: f"farmersdelight:block/pie_{face}" for face in TEXTURES}
            for pie in PIES for suffix in SUFFIXES
        }

    def pack(self, files):
        data = BytesIO()
        with ZipFile(data, "w") as archive:
            for name, content in files.items():
                archive.writestr(name, content)
            for name, textures in self.models.items():
                archive.writestr(name, json.dumps({"textures": textures}))
        return data

    def test_preflight_checks_digest_then_all_declared_members(self):
        with TemporaryDirectory() as directory:
            jar = Path(directory) / "synthetic.jar"
            jar.write_bytes(self.pack(self.files).getvalue())
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()
            preflight(jar, digest, TEXTURES.values())
            jar.write_bytes(self.pack({"unrelated.png": b"not a replacement"}).getvalue())
            with self.assertRaisesRegex(ValueError, "^release input does not match"):
                preflight(jar, digest, TEXTURES.values())
            with self.assertRaisesRegex(ValueError, "missing: .*pie_bottom.png, .*pie_side.png"):
                preflight(jar, hashlib.sha256(jar.read_bytes()).hexdigest(), TEXTURES.values())

    def test_preflight_rejects_empty_and_duplicate_members(self):
        from warnings import catch_warnings, simplefilter
        with TemporaryDirectory() as directory:
            jar = Path(directory) / "synthetic.jar"
            with catch_warnings(), ZipFile(jar, "w") as archive:
                simplefilter("ignore", UserWarning)
                archive.writestr(TEXTURES["bottom"], b"")
                archive.writestr(TEXTURES["side"], b"first")
                archive.writestr(TEXTURES["side"], b"second")
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()
            with self.assertRaisesRegex(ValueError, "duplicate: .*pie_side.png; empty or oversized: .*pie_bottom.png"):
                preflight(jar, digest, TEXTURES.values())

    def test_preflight_rejects_hidden_required_path_alias(self):
        side = TEXTURES["side"]
        alias = side + "Xhidden"
        raw = self.pack({TEXTURES["bottom"]: b"bottom", alias: b"side"}).getvalue()
        self.assertEqual(raw.count(alias.encode()), 2)
        raw = raw.replace(alias.encode(), side.encode() + b"\x00hidden")
        with TemporaryDirectory() as directory:
            jar = Path(directory) / "synthetic.jar"
            jar.write_bytes(raw)
            with self.assertRaisesRegex(ValueError, "noncanonical required path"):
                preflight(jar, hashlib.sha256(raw).hexdigest(), TEXTURES.values())
        with self.assertRaisesRegex(ValueError, "noncanonical pack member"):
            verify(BytesIO(raw), self.files, served=True)

    def test_release_changed_in_place_during_selected_reads_is_rejected(self):
        with TemporaryDirectory() as directory:
            jar = Path(directory) / "synthetic.jar"
            jar.write_bytes(self.pack(self.files).getvalue())
            with ZipFile(jar, "a") as archive:
                archive.comment = b"old-comment"
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()

            def mutate(archive, required):
                members = require_members(archive, required)
                with jar.open("r+b") as source:
                    source.seek(-len(b"old-comment"), 2)
                    source.write(b"new-comment")
                return members

            with patch("stage_release_assets.require_members", side_effect=mutate):
                with self.assertRaisesRegex(ValueError, "changed while verifying"):
                    read_release(jar, digest, TEXTURES.values())

    def test_staging_agrees_with_preflight_without_alternate_sources(self):
        png = {name: b"\x89PNG\r\n\x1a\n" + blob for name, blob in self.files.items()}
        with TemporaryDirectory() as directory:
            root = Path(directory)
            jar = root / "synthetic.jar"
            lock = root / "module-lock.json"
            model_name, textures = next(iter(self.models.items()))
            model = root / "resources" / model_name
            model.parent.mkdir(parents=True)
            model.write_text(json.dumps({"textures": textures}), encoding="utf-8")

            def write_archive(entries, *, repin=False):
                with ZipFile(jar, "w") as archive:
                    for name, blob in entries.items():
                        archive.writestr(name, blob)
                if repin:
                    digest = hashlib.sha256(jar.read_bytes()).hexdigest()
                    lock.write_text(json.dumps({"sha256": digest}), encoding="utf-8")
                    return digest

            unrelated = PREFIX + "textures/block/unrelated.png"
            with patch("stage_release_assets.PORT", root):
                digest = write_archive({**png, unrelated: b"ignored"}, repin=True)
                preflight(jar, digest, TEXTURES.values())
                self.assertEqual(stage(jar), png)

                # Same member names, different bytes, old declared archive digest.
                write_archive({**png, TEXTURES["side"]: png[TEXTURES["side"]] + b"changed"})
                for check in (lambda: preflight(jar, digest, TEXTURES.values()), lambda: stage(jar)):
                    with self.assertRaisesRegex(ValueError, "declared SHA-256"):
                        check()

                # Even a valid pin must not fall back to a local substitute.
                alternate = root / "resources" / TEXTURES["side"]
                alternate.parent.mkdir(parents=True)
                alternate.write_bytes(png[TEXTURES["side"]])
                digest = write_archive({TEXTURES["bottom"]: png[TEXTURES["bottom"]]}, repin=True)
                for check in (lambda: preflight(jar, digest, TEXTURES.values()), lambda: stage(jar)):
                    with self.assertRaisesRegex(ValueError, "missing: .*pie_side.png"):
                        check()

    def test_requires_all_pie_and_slice_references(self):
        self.assertEqual(len(self.models), 16)
        name = PREFIX + "moddedmc/notices/license.txt"
        verify(self.pack({**self.files, name: (PORT / "LICENSE.md").read_bytes()}),
               self.files, served=True)
        self.models[PREFIX + "models/block/chocolate_pie_slice3.json"]["side"] = "moddedmc:block/placeholder"
        with self.assertRaisesRegex(ValueError, "substituted side"):
            verify(self.pack(self.files), self.files, served=True)

    def test_default_art_matches_independently_pinned_release_members(self):
        self.assertEqual(set(bundled()), set(TEXTURES.values()))
        for data in bundled().values():
            self.assertTrue(data.startswith(b"\x89PNG\r\n\x1a\n"))

    def test_already_bundled_assets_do_not_create_duplicate_overlay_members(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            full = bundled()
            self.assertEqual(set(full), set(TEXTURES.values()))
            for name in full:
                local = root / "resources" / name
                local.parent.mkdir(parents=True, exist_ok=True)
                local.write_bytes(full[name])
            model_name, textures = next(iter(self.models.items()))
            model = root / "resources" / model_name
            model.parent.mkdir(parents=True)
            model.write_text(json.dumps({"textures": textures}), encoding="utf-8")
            jar = root / "synthetic.jar"
            jar.write_bytes(self.pack(full).getvalue())
            (root / "module-lock.json").write_text(
                json.dumps({"sha256": hashlib.sha256(jar.read_bytes()).hexdigest()}))
            with patch("stage_release_assets.PORT", root):
                self.assertEqual(stage(jar), {})
                (root / "resources" / TEXTURES["side"]).write_bytes(full[TEXTURES["bottom"]])
                with self.assertRaisesRegex(ValueError, "bundled texture differs"):
                    stage(jar)
                with self.assertRaisesRegex(ValueError, "bundled texture differs"):
                    bundled()

    def test_correct_native_notice_does_not_prove_client_delivery(self):
        native = self.pack({**self.files, "LICENSE.md": (PORT / "LICENSE.md").read_bytes()})
        self.assertEqual(verify(native, self.files, served=False), "LICENSE.md")
        with self.assertRaisesRegex(ValueError, "missing exact source notice"):
            verify(native, self.files, served=True)

    def test_rejects_missing_and_replaced_art(self):
        with self.assertRaisesRegex(ValueError, "expected both exact pie textures"):
            verify(self.pack(self.files), {TEXTURES["side"]: self.files[TEXTURES["side"]]}, served=True)
        with self.assertRaisesRegex(ValueError, "missing"):
            verify(self.pack({}), self.files, served=True)
        with self.assertRaisesRegex(ValueError, "wrong texture bytes"):
            verify(self.pack({**self.files, TEXTURES["bottom"]: b"changed"}), self.files, served=True)


if __name__ == "__main__":
    unittest.main()
