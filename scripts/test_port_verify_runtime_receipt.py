"""Deterministic tests; no build, service, or real artifact is needed."""
import hashlib
from io import BytesIO
from pathlib import Path
import unittest
from unittest.mock import patch
import warnings
from zipfile import ZipFile

import verify_runtime_receipt as verifier


class ReceiptTest(unittest.TestCase):
    def test_docs_only_vs_known_and_unclassified_input(self):
        self.assertEqual(verifier.note_changes(
            ["README.md", "docs/changes.md"], host=True)["runtime_or_unclassified"], [])
        paths = ["engine", "api/src/lib.rs", "Cargo.lock", "docs/config.toml",
                 "scripts/pack-mod.ps1", "mods/create/src/lib.rs"]
        host = verifier.note_changes(paths, host=True)
        self.assertEqual(host["runtime_or_unclassified"], sorted(paths[:-1]))
        self.assertEqual(host["separately_packaged_mods"], paths[-1:])
        self.assertEqual(verifier.note_changes(paths, host=False)["runtime_or_unclassified"],
                         sorted(paths))

    def test_mutable_invalid_and_redirected_paths(self):
        root = Path.cwd().resolve()
        for path in ("target/pack/pack-dev.exe", "target/host-xyz/pack-dev.exe",
                     "target/host-abcdefab/../pack-dev.exe", "../target/host-abcdefab/pack-dev.exe",
                     "target/host-abcdefab/other.exe"):
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, "unapproved"):
                verifier.artifact_path(root, path, host=True)
        with patch.object(Path, "resolve", return_value=root / "redirected"):
            with self.assertRaisesRegex(ValueError, "redirected"):
                verifier.artifact_path(root, "target/host-abcdefab/pack-dev.exe", host=True)
        with patch.object(Path, "resolve", autospec=True, side_effect=lambda p, **_: p):
            for path, host in (("target/host-history-aabbccdd/pack-dev.exe", True),
                               ("target/mods-example/example.mmc", False)):
                self.assertEqual(verifier.artifact_path(root, path, host=host), root / path)

    def test_digest_match_and_mismatch(self):
        expected = hashlib.sha256(b"accepted bytes").hexdigest()
        with patch.object(verifier, "artifact_path"), patch.object(
                Path, "open", side_effect=lambda *_: BytesIO(b"accepted bytes")) as _mock:
            # Return a Path so the fake delegates to the patched byte stream.
            verifier.artifact_path.return_value = Path("fixture")
            self.assertEqual(verifier.digest(Path("."), "fixture", expected, host=True), expected)
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                verifier.digest(Path("."), "fixture", "0" * 64, host=True)

    def test_engine_parent_tree_is_not_the_submodule_gitlink(self):
        pin = "2" * 40
        with patch.object(verifier, "git", return_value=f"160000 commit {pin}\tengine/pumpkin\n") as git:
            self.assertEqual(verifier.engine_pin(Path("."), "base"), pin)
            git.assert_called_once_with(Path("."), "ls-tree", "base", "--", "engine/pumpkin")
        with patch.object(verifier, "git", return_value=f"040000 tree {'a' * 40}\tengine\n"):
            with self.assertRaisesRegex(ValueError, "no engine/pumpkin"):
                verifier.engine_pin(Path("."), "base")

    def test_qa_edits_are_not_runtime_but_unknown_paths_are(self):
        paths = ["tests/scenarios/foo.txt", "scripts/port_foo.py", "scripts/build.ps1"]
        result = verifier.note_changes(paths, host=True)
        self.assertEqual(result["qa_and_importer"], sorted(paths[:2]))
        self.assertEqual(result["runtime_or_unclassified"], paths[2:])

    def archive_fixture(self, *, duplicate=False, asset=b"approved asset"):
        buffer = BytesIO()
        with ZipFile(buffer, "w") as zip_file:
            zip_file.writestr("mod.json", '{"id":"example","version":"1.2","abi":1}')
            zip_file.writestr("windows-x86_64.dll", b"DLL fixture")
            zip_file.writestr("assets/example/data.json", asset)
            if duplicate:
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore", UserWarning)
                    zip_file.writestr("windows-x86_64.dll", b"substitute")
        data = buffer.getvalue()
        return data, {"sha256": hashlib.sha256(data).hexdigest(),
                      "dll_sha256": hashlib.sha256(b"DLL fixture").hexdigest(),
                      "id": "example", "version": "1.2", "abi": 1}

    def test_archive_links_digest_dll_and_metadata(self):
        data, pkg = self.archive_fixture()
        with patch.object(Path, "open", side_effect=lambda *_: BytesIO(data)):
            result = verifier.archive_receipt(Path("example.mmc"), pkg)
            self.assertEqual((result["id"], result["abi"], result["entries"]), ("example", 1, 3))
            for key, value, error in (
                    ("sha256", "0" * 64, "package SHA-256"),
                    ("dll_sha256", "0" * 64, "embedded DLL SHA-256"),
                    ("abi", 2, "version/ABI mismatch")):
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, error):
                    verifier.archive_receipt(Path("example.mmc"), pkg | {key: value})

    def test_archive_rejects_duplicate_even_with_matching_hash(self):
        data, pkg = self.archive_fixture(duplicate=True)
        with patch.object(Path, "open", side_effect=lambda *_: BytesIO(data)):
            with self.assertRaisesRegex(ValueError, "duplicate archive member"):
                verifier.archive_receipt(Path("example.mmc"), pkg)

    def test_external_package_requires_exact_canonical_file(self):
        root = Path.cwd().resolve()
        path = root / "example.mmc"
        with patch.object(Path, "resolve", autospec=True, side_effect=lambda p, **_: p):
            with self.assertRaisesRegex(ValueError, "unapproved"):
                verifier.package_path(root, str(path), (root,))
            self.assertEqual(verifier.package_path(root, str(path), (path,)), path)

    def test_preflight_never_reports_gameplay(self):
        for matches, code, expected in ((True, 0, "ready"), (False, 1, "stale_inputs")):
            result, actual = verifier.preflight_outcome(
                {"host": {"input_match": True}, "packages": [{"input_match": matches}]})
            self.assertEqual((actual, result["phase"], result["outcome"], result["gameplay"]),
                             (code, "artifact_preflight", expected, "not_run"))

    def test_receipt_cannot_hide_conflicting_fields_or_use_a_moving_build_ref(self):
        with self.assertRaisesRegex(ValueError, "duplicate JSON field"):
            verifier.unique_fields([("sha256", "old"), ("sha256", "new")])
        with self.assertRaisesRegex(ValueError, "full Git commit"):
            verifier.recorded_commit(Path("."), "HEAD")
        with patch.object(verifier, "object_id", return_value="a" * 40) as resolve:
            self.assertEqual(verifier.recorded_commit(Path("."), "a" * 40), "a" * 40)
            resolve.assert_called_once_with(Path("."), "a" * 40 + "^{commit}")

    def test_only_audited_auxiliary_paths_clear_host_drift(self):
        paths = sorted(verifier.AUDITED_AUXILIARY_PATHS)
        host = verifier.note_changes(paths, host=True)
        self.assertEqual(host["runtime_or_unclassified"], [])
        self.assertEqual(host["qa_and_importer"], paths)
        self.assertFalse(verifier.package_inputs_match(verifier.note_changes(paths, host=False)))
        for path in ("scripts/ReadNewRuntime.java", "scripts/pack-mod.ps1",
                     "engine/moddedmc-host/src/content_pack.rs", "api/src/content.rs",
                     "packs/buja/pack.lock", "config/runtime.json"):
            with self.subTest(path=path):
                self.assertEqual(verifier.note_changes([path], host=True)
                                 ["runtime_or_unclassified"], [path])
                self.assertFalse(verifier.package_inputs_match(
                    verifier.note_changes([path], host=False)))

    def test_generated_fixture_and_packaged_asset_still_need_package_review(self):
        for path in ("tests/fixtures/port-import/example.json", "scripts/port_factories.py",
                     "mods/example/resources/assets/example/models/item/example.json"):
            with self.subTest(path=path):
                self.assertEqual(verifier.note_changes([path], host=True)
                                 ["runtime_or_unclassified"], [])
                self.assertFalse(verifier.package_inputs_match(
                    verifier.note_changes([path], host=False)))
        self.assertTrue(verifier.package_inputs_match(
            verifier.note_changes(["docs/PORT-IMPORT.md"], host=False)))

    def test_approved_path_and_identical_dll_metadata_cannot_mask_asset_replacement(self):
        _, accepted = self.archive_fixture()
        changed, replacement = self.archive_fixture(asset=b"mutated asset!")
        self.assertEqual(accepted["dll_sha256"], replacement["dll_sha256"])
        self.assertNotEqual(accepted["sha256"], replacement["sha256"])
        root = Path.cwd().resolve()
        path = root / "example.mmc"
        with (patch.object(Path, "resolve", autospec=True, side_effect=lambda p, **_: p),
              patch.object(Path, "open", side_effect=lambda *_: BytesIO(changed))):
            approved = verifier.package_path(root, str(path), (path,))
            with self.assertRaisesRegex(ValueError, "package SHA-256 mismatch"):
                verifier.archive_receipt(approved, accepted)

    def test_output_paths_are_reported_separately_from_auxiliary_source(self):
        auxiliary = "scripts/ReadRegistrations.java"
        outputs = ["mods/example/resources/assets/example/item.json",
                   "tests/fixtures/port-import/factory-evidence.json"]
        paths = [auxiliary, *outputs]
        host = verifier.note_changes(paths, host=True)
        pkg = verifier.note_changes(paths, host=False)
        self.assertEqual(host["runtime_or_unclassified"], [])
        self.assertEqual(host["package_or_fixture_outputs"], outputs)
        self.assertEqual(pkg["package_or_fixture_outputs"], outputs)
        self.assertEqual(verifier.note_changes([auxiliary], host=False)
                         ["package_or_fixture_outputs"], [])
        self.assertFalse(verifier.package_inputs_match(pkg))

    def test_fingerprint_from_receipt_must_match_git(self):
        with patch.object(verifier, "object_id", return_value="actual"):
            with self.assertRaisesRegex(ValueError, "Git fingerprint mismatch"):
                verifier.expect(Path("."), "old:api", "claimed")


if __name__ == "__main__":
    unittest.main()
