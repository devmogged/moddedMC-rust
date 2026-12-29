"""Deterministic tests; no build, service, or real artifact is needed."""
import errno
import hashlib
import json
from io import BytesIO
import os
from pathlib import Path
import stat
import subprocess
import sys
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import DEFAULT, patch
import warnings
from zipfile import ZipFile

import verify_runtime_receipt as verifier


class ReceiptTest(unittest.TestCase):
    def test_git_read_command_ignores_ambient_git_environment(self):
        inherited = {"git_dir": "redirected", "GiT_Work_Tree": "redirected",
                     "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "core.worktree",
                     "GIT_CONFIG_VALUE_0": "redirected", "GIT_NO_REPLACE_OBJECTS": "0",
                     "git_no_lazy_fetch": "0", "GIT_OPTIONAL_LOCKS": "1",
                     "PATH": "synthetic path", "GITHUB_TOKEN": "inert"}
        with (patch.object(verifier.os, "environ", inherited),
              patch.object(verifier.subprocess, "check_output", return_value=b"fixture\n") as run):
            self.assertEqual(verifier.git(Path("."), "rev-parse", "HEAD"), "fixture\n")
        args, kwargs = run.call_args
        self.assertEqual(args, (["git", "--no-replace-objects", "rev-parse", "HEAD"],))
        self.assertEqual(kwargs["cwd"], Path("."))
        self.assertEqual(kwargs["env"], {
            "PATH": "synthetic path", "GITHUB_TOKEN": "inert",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_NO_REPLACE_OBJECTS": "1", "GIT_NO_LAZY_FETCH": "1",
            "GIT_OPTIONAL_LOCKS": "0", "GIT_TERMINAL_PROMPT": "0",
            "GIT_ALLOW_PROTOCOL": "",
        })

    def test_git_receipt_scope_reads_real_tree_not_replacement_or_caller(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_git_receipt_scope)

    def _exercise_git_receipt_scope(self, root):
        def raw_git(*args):
            return subprocess.check_output(["git", *args], cwd=root).decode("utf-8").strip()

        raw_git("init")
        raw_git("config", "user.name", "Fixture Test")
        raw_git("config", "user.email", "fixture@example.invalid")
        raw_git("config", "core.autocrlf", "false")
        path = root / "engine" / "host_fixture.rs"
        path.parent.mkdir()
        path.write_bytes(b"old host input\n")
        raw_git("add", ".")
        raw_git("commit", "-m", "old owned host fixture")
        old = raw_git("rev-parse", "HEAD")
        path.write_bytes(b"new host input\n")
        raw_git("add", ".")
        raw_git("commit", "-m", "changed owned host fixture")
        new = raw_git("rev-parse", "HEAD")
        self.assertNotEqual(old, new)
        expected = verifier.note_changes(["engine/host_fixture.rs"], host=True)
        self.assertEqual(verifier.scope(root, old, new, host=True), expected)

        # The unguarded Git diff sees the replacement's old tree, which
        # would hide the host input change from the compatibility receipt.
        raw_git("replace", new, old)
        self.assertEqual(raw_git("diff", "--name-only", old, new, "--"), "")
        self.assertEqual(verifier.scope(root, old, new, host=True), expected)

        # Both paths are owned temporary repositories from the sentinel
        # helper. Never point a test's Git variables at the real caller.
        caller = root.parent / "caller"
        with patch.dict(os.environ, {
            "GIT_DIR": str(caller / ".git"),
            "GIT_WORK_TREE": str(caller),
            "GIT_INDEX_FILE": str(caller / ".git/index"),
            "GIT_OBJECT_DIRECTORY": str(caller / ".git/objects"),
            "GIT_CONFIG_COUNT": "1",
            "GIT_CONFIG_KEY_0": "core.worktree",
            "GIT_CONFIG_VALUE_0": str(caller),
            "GIT_NO_REPLACE_OBJECTS": "0",
        }):
            self.assertEqual(verifier.object_id(root, "HEAD"), new)
            self.assertEqual(Path(verifier.git(root, "rev-parse", "--show-toplevel").strip()).resolve(),
                             root)
            self.assertEqual(verifier.scope(root, old, new, host=True), expected)

        # Local diff preferences must not hide a changed engine gitlink.
        # Use existing owned commit IDs as inert gitlink targets; no nested
        # repository or external source is opened.
        raw_git("replace", "-d", new)
        raw_git("update-index", "--add", "--cacheinfo", f"160000,{old},engine/pumpkin")
        raw_git("commit", "-m", "old owned engine pin")
        before = raw_git("rev-parse", "HEAD")
        raw_git("update-index", "--add", "--cacheinfo", f"160000,{new},engine/pumpkin")
        raw_git("commit", "-m", "new owned engine pin")
        after = raw_git("rev-parse", "HEAD")
        expected_pin = verifier.note_changes(["engine/pumpkin"], host=True)
        self.assertEqual(verifier.scope(root, before, after, host=True), expected_pin)
        raw_git("config", "diff.ignoreSubmodules", "all")
        self.assertEqual(raw_git("diff", "--name-only", before, after, "--"), "")
        self.assertEqual(verifier.scope(root, before, after, host=True), expected_pin)

    def test_engine_index_rejects_incomplete_or_unmerged_entries(self):
        normal = f"H 100644 {'a' * 40} 0\tsource.txt\0"
        with patch.object(verifier, "git", return_value=normal):
            verifier.check_engine_index(Path("."))
        for raw in (normal[:-1], normal.replace(" 0\t", " 2\t")):
            with (self.subTest(index=raw),
                  patch.object(verifier, "git", return_value=raw),
                  self.assertRaisesRegex(ValueError, "index")):
                verifier.check_engine_index(Path("."))
        with (patch.object(verifier, "git", return_value=normal.replace("100644", "160000")),
              self.assertRaisesRegex(ValueError, "nested submodule needs review")):
            verifier.check_engine_index(Path("."))

    def test_engine_checkout_refuses_redirected_directory_components_before_git(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve() / "checkout"
            engine = root / "engine"
            nested = engine / "pumpkin"
            nested.mkdir(parents=True)
            plain = SimpleNamespace(st_mode=stat.S_IFDIR, st_file_attributes=0)
            reparse = 0x400
            bad_metadata = (
                SimpleNamespace(st_mode=stat.S_IFLNK, st_file_attributes=0),
                SimpleNamespace(st_mode=stat.S_IFREG, st_file_attributes=0),
                SimpleNamespace(st_mode=stat.S_IFDIR, st_file_attributes=reparse),
            )
            for bad_path in (engine, nested):
                for bad_info in bad_metadata:
                    paths = []

                    def inspect(path):
                        paths.append(path)
                        if path == bad_path:
                            return bad_info
                        if path == engine:
                            return plain
                        raise AssertionError("redirected ancestor traversed")

                    with (self.subTest(path=bad_path, metadata=bad_info),
                          patch.object(stat, "FILE_ATTRIBUTE_REPARSE_POINT", reparse, create=True),
                          patch.object(Path, "lstat", autospec=True, side_effect=inspect),
                          patch.object(Path, "resolve", side_effect=AssertionError("redirect followed")),
                          patch.object(verifier, "git") as calls,
                          self.assertRaisesRegex(ValueError, "checkout location")):
                        verifier.checkout_engine(root)
                    calls.assert_not_called()
                    self.assertEqual(paths, [engine] if bad_path == engine else [engine, nested])

            with (patch.object(Path, "resolve", return_value=root / "elsewhere"),
                  patch.object(verifier, "git") as calls,
                  self.assertRaisesRegex(ValueError, "checkout location")):
                verifier.checkout_engine(root)
            calls.assert_not_called()

    def test_engine_checkout_cannot_hide_tracked_changes_or_run_configured_filters(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_engine_checkout)

    def _exercise_engine_checkout(self, root):
        def raw_git(repo, *args):
            return subprocess.check_output(["git", *args], cwd=repo).decode("utf-8").strip()

        def init(repo):
            raw_git(repo, "init")
            raw_git(repo, "config", "user.name", "Fixture Test")
            raw_git(repo, "config", "user.email", "fixture@example.invalid")
            raw_git(repo, "config", "core.autocrlf", "false")

        init(root)
        nested = root / "engine" / "pumpkin"
        nested.mkdir(parents=True)
        init(nested)
        source = nested / "source.txt"
        pristine = b"owned engine fixture\n"
        source.write_bytes(pristine)
        raw_git(nested, "add", "source.txt")
        raw_git(nested, "commit", "-m", "owned engine fixture")
        pin = raw_git(nested, "rev-parse", "HEAD")
        raw_git(root, "update-index", "--add", "--cacheinfo", f"160000,{pin},engine/pumpkin")
        raw_git(root, "commit", "-m", "owned root gitlink")
        expected = {"root_head": raw_git(root, "rev-parse", "HEAD"), "nested_head": pin}
        with patch.object(verifier, "git", wraps=verifier.git) as calls:
            self.assertEqual(verifier.checkout_engine(root), expected)
        self.assertIn(
            (nested, "-c", "core.fsmonitor=false", "status", "--porcelain", "--untracked-files=normal"),
            [call.args for call in calls.call_args_list],
        )

        source.write_bytes(b"changed ordinary fixture\n")
        with self.assertRaisesRegex(ValueError, "checkout is dirty"):
            verifier.checkout_engine(root)
        source.write_bytes(pristine)
        self.assertEqual(verifier.checkout_engine(root), expected)

        for flag in ("assume-unchanged", "skip-worktree"):
            with self.subTest(flag=flag):
                raw_git(nested, "update-index", "--" + flag, "source.txt")
                source.write_bytes(b"changed hidden fixture\n")
                self.assertEqual(raw_git(nested, "status", "--porcelain", "--untracked-files=normal"), "")
                with self.assertRaisesRegex(ValueError, "index has hidden or unresolved"):
                    verifier.checkout_engine(root)
                source.write_bytes(pristine)
                raw_git(nested, "update-index", "--no-" + flag, "source.txt")
                self.assertEqual(verifier.checkout_engine(root), expected)

        real_git = verifier.git

        def no_status(repo, *args):
            if "status" in args:
                raise AssertionError("status must not run with a configured filter")
            return real_git(repo, *args)

        for kind in ("clean", "process"):
            with self.subTest(filter=kind):
                key = "filter.synthetic." + kind
                raw_git(nested, "config", key, "inert-receipt-filter-never-run")
                with (patch.object(verifier, "git", side_effect=no_status),
                      self.assertRaisesRegex(ValueError, "clean/process filters need review")):
                    verifier.checkout_engine(root)
                raw_git(nested, "config", "--unset", key)
                self.assertEqual(verifier.checkout_engine(root), expected)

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
        with (patch.object(Path, "resolve", autospec=True, side_effect=lambda p, **_: p),
              patch.object(Path, "lstat", return_value=SimpleNamespace(st_mode=stat.S_IFREG, st_nlink=1))):
            for path, host in (("target/host-history-aabbccdd/pack-dev.exe", True),
                               ("target/mods-example/example.mmc", False)):
                self.assertEqual(verifier.artifact_path(root, path, host=host), root / path)

    def test_stable_artifact_selection_accepts_regular_owned_and_approved_files(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary).resolve()
            root = base / "checkout"
            host = root / "target/host-abcdefab/pack-dev.exe"
            package = root / "target/mods-example/example.mmc"
            external = base / "approved.mmc"
            for path in (host, package, external):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"inert fixture")
            self.assertEqual(verifier.artifact_path(root, host.relative_to(root).as_posix(), host=True), host)
            expected = hashlib.sha256(b"inert fixture").hexdigest()
            self.assertEqual(verifier.digest(root, host.relative_to(root).as_posix(), expected, host=True), expected)
            self.assertEqual(verifier.package_path(root, package.relative_to(root).as_posix(), ()), package)
            self.assertEqual(verifier.package_path(root, str(external), (external,)), external)

            for path in (host, package, external):
                path.unlink()
                path.mkdir()
            with patch.object(Path, "open", side_effect=AssertionError("nonregular artifact opened")):
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.digest(root, host.relative_to(root).as_posix(), "0" * 64, host=True)
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.package_path(root, package.relative_to(root).as_posix(), ())
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.package_path(root, str(external), (external,))

    def test_stable_artifact_selection_refuses_hardlinks(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary).resolve()
            root = base / "checkout"
            host = root / "target/host-abcdefab/pack-dev.exe"
            package = root / "target/mods-example/example.mmc"
            external = base / "approved.mmc"
            external.write_bytes(b"inert fixture")
            try:
                for path in (host, package):
                    path.parent.mkdir(parents=True)
                    os.link(external, path)
            except NotImplementedError:
                self.skipTest("hard links unavailable")
            except OSError as error:
                if error.errno not in (errno.EACCES, errno.EPERM, errno.ENOSYS, errno.ENOTSUP):
                    raise
                self.skipTest("hard links unavailable on fixture filesystem")
            self.assertEqual(external.stat().st_nlink, 3)
            with patch.object(Path, "open", side_effect=AssertionError("hardlinked artifact opened")):
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.digest(root, host.relative_to(root).as_posix(), "0" * 64, host=True)
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.package_path(root, package.relative_to(root).as_posix(), ())
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.package_path(root, str(external), (external,))
            host.unlink()
            package.unlink()
            self.assertEqual(verifier.package_path(root, str(external), (external,)), external)

    @unittest.skipUnless(hasattr(os, "mkfifo"), "FIFO creation unavailable")
    def test_stable_artifact_selection_refuses_fifo_without_opening(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary).resolve()
            root = base / "checkout"
            host = root / "target/host-abcdefab/pack-dev.exe"
            external = base / "approved.mmc"
            host.parent.mkdir(parents=True)
            try:
                os.mkfifo(host)
                os.mkfifo(external)
            except NotImplementedError:
                self.skipTest("FIFO creation unavailable")
            except OSError as error:
                if error.errno not in (errno.EACCES, errno.EPERM, errno.ENOSYS, errno.ENOTSUP):
                    raise
                self.skipTest("FIFO creation unavailable on fixture filesystem")
            with patch.object(Path, "open", side_effect=AssertionError("FIFO opened")):
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.digest(root, host.relative_to(root).as_posix(), "0" * 64, host=True)
                with self.assertRaisesRegex(ValueError, "regular single-link"):
                    verifier.package_path(root, str(external), (external,))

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

    def archive_fixture(self, *, duplicate=False, asset=b"approved asset",
                        manifest='{"id":"example","version":"1.2","abi":1}'):
        buffer = BytesIO()
        with ZipFile(buffer, "w") as zip_file:
            zip_file.writestr("mod.json", manifest)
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

    def test_archive_manifest_and_receipt_require_typed_identity(self):
        # These are in-memory fixtures, not a current-host ABI assertion.
        for abi in (0, 1, 0xFFFFFFFF):
            data, pkg = self.archive_fixture(
                manifest=f'{{"id":"example","version":"1.2","abi":{abi}}}')
            with patch.object(Path, "open", side_effect=lambda *_: BytesIO(data)):
                result = verifier.archive_receipt(Path("example.mmc"), pkg | {"abi": abi})
                self.assertEqual((result["id"], result["version"], result["abi"]),
                                 ("example", "1.2", abi))

        for manifest in (
                '{"id":"example","version":"1.2","abi":true}',
                '{"id":"example","version":"1.2","abi":1.0}',
                '{"id":"example","version":"1.2","abi":-1}',
                '{"id":"example","version":"1.2","abi":4294967296}',
                '{"id":1,"version":"1.2","abi":1}',
                '{"id":"example","version":2,"abi":1}',
                '{"id":"example","version":"1.2"}',
                '[]', 'null'):
            data, pkg = self.archive_fixture(manifest=manifest)
            with (self.subTest(manifest=manifest),
                  patch.object(Path, "open", side_effect=lambda *_: BytesIO(data)),
                  self.assertRaisesRegex(ValueError, r"package (identity|id/version/ABI) must be")):
                verifier.archive_receipt(Path("example.mmc"), pkg)

        _, pkg = self.archive_fixture()
        for invalid in ({"abi": True}, {"abi": 1.0}, {"abi": -1}, {"abi": 0x100000000},
                        {"id": False}, {"version": 2}, {"abi": None}):
            with (self.subTest(receipt=invalid),
                  patch.object(Path, "open", side_effect=AssertionError("invalid receipt opened archive")),
                  self.assertRaisesRegex(ValueError, "package id/version/ABI must be")):
                verifier.archive_receipt(Path("example.mmc"), pkg | invalid)
        for invalid in ([], None):
            with (self.subTest(receipt=invalid),
                  patch.object(Path, "open", side_effect=AssertionError("invalid receipt opened archive")),
                  self.assertRaisesRegex(ValueError, "package identity must be")):
                verifier.archive_receipt(Path("example.mmc"), invalid)

    def test_archive_receipt_validates_both_expected_digest_strings_before_reads(self):
        data, pkg = self.archive_fixture()
        for field, label in (("sha256", "package"), ("dll_sha256", "embedded DLL")):
            for invalid in (None, True, 1, 1.0, [], {}, "", "0" * 63, "0" * 65, "g" * 64):
                with (self.subTest(field=field, value=invalid),
                      patch.object(Path, "open", side_effect=AssertionError("invalid digest opened archive")),
                      self.assertRaisesRegex(ValueError, f"invalid expected {label} SHA-256")):
                    verifier.archive_receipt(Path("example.mmc"), pkg | {field: invalid})

        uppercase = pkg | {"sha256": pkg["sha256"].upper(), "dll_sha256": pkg["dll_sha256"].upper()}
        with patch.object(Path, "open", side_effect=lambda *_: BytesIO(data)):
            result = verifier.archive_receipt(Path("example.mmc"), uppercase)
        self.assertEqual(result["sha256"], pkg["sha256"])
        self.assertEqual(result["dll_sha256"], pkg["dll_sha256"])

    def test_archive_rejects_duplicate_even_with_matching_hash(self):
        data, pkg = self.archive_fixture(duplicate=True)
        with patch.object(Path, "open", side_effect=lambda *_: BytesIO(data)):
            with self.assertRaisesRegex(ValueError, "duplicate archive member"):
                verifier.archive_receipt(Path("example.mmc"), pkg)

    def test_external_package_requires_exact_canonical_file(self):
        root = Path.cwd().resolve()
        path = root / "example.mmc"
        with (patch.object(Path, "resolve", autospec=True, side_effect=lambda p, **_: p),
              patch.object(Path, "lstat", return_value=SimpleNamespace(st_mode=stat.S_IFREG, st_nlink=1))):
            with self.assertRaisesRegex(ValueError, "unapproved"):
                verifier.package_path(root, str(path), (root,))
            self.assertEqual(verifier.package_path(root, str(path), (path,)), path)

    def test_recorded_host_abi_reads_unique_literal_from_exact_host_source(self):
        fixture = Path("inert-fixture")
        host = "a" * 40
        for abi in (0, 1, 17, 0xFFFFFFFF):
            text = (f"//! Historical API\n\nuse std::ffi::c_void;\n\n"
                    f"/// Major version.\npub const ABI_VERSION: u32 = {abi};\n")
            with (self.subTest(abi=abi),
                  patch.object(verifier, "git", return_value=text) as read):
                self.assertEqual(verifier.recorded_host_abi(fixture, host), abi)
                read.assert_called_once_with(fixture, "cat-file", "blob", f"{host}:api/src/abi.rs")

        for text in (
                "", "// pub const ABI_VERSION: u32 = 1;\n",
                "/*\npub const ABI_VERSION: u32 = 1;\n*/\n",
                'const TEXT: &str = r#"\npub const ABI_VERSION: u32 = 1;\n"#;\n',
                "mod hidden {\npub const ABI_VERSION: u32 = 1;\n}\n",
                "#[cfg(unix)]\npub const ABI_VERSION: u32 = 1;\n",
                "pub const ABI_VERSION: u32 = 1 + 1;\n",
                "pub const ABI_VERSION: u64 = 1;\n",
                "pub const ABI_VERSION: u32 = 4294967296;\n",
                "pub const ABI_VERSION: u32 = 1;\npub const ABI_VERSION: u32 = 2;\n"):
            with (self.subTest(source=text), patch.object(verifier, "git", return_value=text),
                  self.assertRaisesRegex(ValueError, "no unique supported ABI_VERSION literal")):
                verifier.recorded_host_abi(fixture, host)

    def test_package_receipt_array_rejects_malformed_types_before_reads(self):
        # The real verify() must refuse explicit empty non-array values,
        # which previously skipped the package loop. No Git or artifact reads.
        with (patch.object(verifier, "recorded_commit", side_effect=AssertionError("invalid receipt reached Git")) as git,
              patch.object(verifier, "digest", side_effect=AssertionError("invalid receipt reached artifact")) as digest):
            for wrong in ({}, "", None, False, 0, 0.0, {"mod": "example"}, "example"):
                with (self.subTest(packages=wrong),
                      self.assertRaisesRegex(ValueError, "receipt packages must be a JSON array")):
                    verifier.verify(Path("inert-fixture"), {"packages": wrong}, "HEAD")
            for wrong in (None, [], "", False):
                with (self.subTest(receipt=wrong),
                      self.assertRaisesRegex(ValueError, "receipt must be a JSON object")):
                    verifier.verify(Path("inert-fixture"), wrong, "HEAD")
            git.assert_not_called()
            digest.assert_not_called()

    def test_package_receipt_array_keeps_absent_empty_and_list_paths(self):
        # Exercise the actual verify/preflight flow with an inert accepted
        # host and package; all external Git/file operations are mocked.
        before = "a" * 40
        pin = "b" * 40
        after = "c" * 40
        fixture = Path("inert-fixture")
        receipt = {"root": before, "engine": pin, "api": before,
                   "path": "target/host-aaaaaaaa", "host": "1" * 64, "bot": "2" * 64}
        package = {"mod": "example", "root": before, "tree": before,
                   "api": before, "engine": pin, "path": "target/mods-proof/example.mmc",
                   "id": "example", "version": "1", "abi": 1,
                   "sha256": "3" * 64, "dll_sha256": "4" * 64}
        archived = {"id": "example", "version": "1", "abi": 1,
                    "sha256": "3" * 64, "dll_sha256": "4" * 64, "entries": 2}
        with patch.multiple(
                verifier, recorded_commit=DEFAULT, object_id=DEFAULT,
                expect_engine=DEFAULT, expect=DEFAULT, checkout_engine=DEFAULT,
                scope=DEFAULT, engine_pin=DEFAULT, digest=DEFAULT,
                package_path=DEFAULT, archive_receipt=DEFAULT, git=DEFAULT) as mocks:
            mocks["recorded_commit"].side_effect = lambda root, ref: ref
            mocks["object_id"].return_value = after
            mocks["git"].return_value = "pub const ABI_VERSION: u32 = 1;\n"
            mocks["checkout_engine"].return_value = {"root_head": before, "nested_head": pin}
            mocks["scope"].side_effect = lambda root, old, new, *, host: verifier.note_changes([], host=host)
            mocks["engine_pin"].return_value = pin
            mocks["digest"].side_effect = lambda root, path, expected, *, host: expected
            mocks["package_path"].return_value = Path("inert-example.mmc")
            mocks["archive_receipt"].return_value = archived
            missing = verifier.verify(fixture, receipt, "HEAD")
            empty = verifier.verify(fixture, receipt | {"packages": []}, "HEAD")
            self.assertEqual(missing, empty)
            self.assertEqual(empty["packages"], [])
            result, code = verifier.preflight_outcome(empty)
            self.assertEqual((result["outcome"], code), ("ready", 0))
            mocks["package_path"].assert_not_called()
            mocks["archive_receipt"].assert_not_called()
            mocks["git"].assert_not_called()
            listed = verifier.verify(fixture, receipt | {"packages": [package]}, "HEAD")
            self.assertEqual(listed["base"], after)
            mocks["git"].assert_called_once_with(fixture, "cat-file", "blob",
                                                  f"{before}:api/src/abi.rs")
            self.assertEqual(listed["packages"][0]["mod"], package["mod"])
            self.assertEqual(listed["packages"][0]["archive"], archived)
            result, code = verifier.preflight_outcome(listed)
            self.assertEqual((result["outcome"], code), ("ready", 0))
            mocks["package_path"].assert_called_once_with(fixture, package["path"], ())
            mocks["archive_receipt"].assert_called_once_with(Path("inert-example.mmc"), package)

            # Refuse all incompatible declared packages before reading even
            # the first compatible artifact or invoking the archive checker.
            for key in ("checkout_engine", "digest", "package_path", "archive_receipt", "git"):
                mocks[key].reset_mock()
            wrong = package | {"abi": 2}
            mocks["archive_receipt"].return_value = archived | {"abi": 2}
            with self.assertRaisesRegex(ValueError, "package ABI 2 does not match selected host ABI 1"):
                verifier.verify(fixture, receipt | {"packages": [package, wrong]}, "HEAD")
            mocks["git"].assert_called_once_with(fixture, "cat-file", "blob",
                                                  f"{before}:api/src/abi.rs")
            for key in ("checkout_engine", "digest", "package_path", "archive_receipt"):
                mocks[key].assert_not_called()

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
              patch.object(Path, "lstat", return_value=SimpleNamespace(st_mode=stat.S_IFREG, st_nlink=1)),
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


@unittest.skipUnless(sys.platform == "linux" and os.uname().machine == "x86_64"
                     and Path("/usr/bin/readelf").is_file()
                     and Path("/lib64/ld-linux-x86-64.so.2").is_file()
                     and Path("/lib/x86_64-linux-gnu/libc.so.6").is_file(),
                     "Linux x86-64 loader/readelf layout required")
class LinuxCommonRestoreTest(unittest.TestCase):
    # Inert binary strings only. No product archive, real ELF execution,
    # provider, project checkout, build or network access is required.
    JOB = "common-v2-bot-00573a71-d067-r3"
    COMPILE_TREE = "08e1bf2cbe2c170d7a6175c287c82112710d5f6f"
    OWNER = "d06740ebd2739f98afb125ea2f076abf1cb89037"
    LOADER = "/lib64/ld-linux-x86-64.so.2"

    @staticmethod
    def pin(raw):
        return len(raw), hashlib.sha256(raw).hexdigest()

    @staticmethod
    def compact(obj):
        return (json.dumps(obj, sort_keys=True, separators=(",", ":")) + "\n").encode()

    def fixture(self, parent, *, duplicate=False, extra_rows=(), current=False, bad_current=None):
        files = {n: ("inert " + n).encode("ascii") for n in
                 ("pack-dev", "moddedmc-harness", "moddedmc-bot")}
        elf = {"class": "ELF64", "machine": "x86-64", "interpreter": self.LOADER,
               "needed": ["ld-linux-x86-64.so.2", "libc.so.6"],
               "version_requirements_by_library": {"libc.so.6": ["GLIBC_2.34"]}}
        authority = {"source": {"cofit_tree": self.COMPILE_TREE,
                                "exact_external_compile_fixture_rows": list(extra_rows)},
                     "owner": {"owner": self.OWNER}, "native_server": {},
                     "image_tools": {"toolchain": "1.100.0-x86_64-unknown-linux-gnu"}}
        job, name, status = self.JOB, "common-v2-bot-00573a71-d067.tar", (
            "DURABLE_COMMON_PREBUILT_AWAIT_COLAB_CROSS_HOST_QUALIFICATION")
        stages = [{"rc": 0} for _ in range(19)]
        manifest_extra = {}
        profile = None
        if current:
            profile = dict(verifier._LINUX_COMMON_CURRENT)
            profile.update(job="inert-current-common", name="inert-current-common.tar",
                           source_head="a" * 40, compiled_tree="b" * 40, owner="c" * 40,
                           owner_tree="d" * 40, source_custody=(2, 3, "a" * 64, "b" * 64),
                           owner_custody=(4, 5, "c" * 64, "d" * 64),
                           native_server=(7, "e" * 40, "e" * 64), terminal=(8, "f" * 64),
                           stages=("inert-strict", "inert-elf"), remote_volume="private-current",
                           remote_prefix="common-prebuilt/inert-current/",
                           remote_external="common-prebuilt/inert-current/terminal-external-readback.json")
            job, name, status = profile["job"], profile["name"], profile["external_status"]
            authority["source"].update(head=profile["source_head"], cofit=profile["source_head"],
                                       cofit_tree=profile["compiled_tree"], head_tree=profile["compiled_tree"],
                                       rows=2, bytes=3, selected_metadata_sha256="a" * 64,
                                       selected_manifest_sha256="b" * 64,
                                       no_private_guarded_or_impulse_graft=True)
            authority["owner"].update(owner=profile["owner"], owner_tree=profile["owner_tree"],
                                      rows=4, bytes=5, selected_metadata_sha256="c" * 64,
                                      selected_manifest_sha256="d" * 64)
            authority["native_server"] = dict(bytes=7, sha1="e" * 40, sha256="e" * 64)
            for key in ("actual_compiler_datapack_member_verified", "before_strict_server_pin_verified",
                        "after_compiler_server_pin_verified", "local_server_env", "no_download_fallback",
                        "owned_exact_copy", "private_pair_verified"):
                authority["native_server"][key] = True
            authority["image_tools"]["no_tool_download"] = True
            elf.update(actual_loader_verify_rc=0, actual_loader_list_rc=0)
            manifest_extra = dict(schema=1, same_immutable_image_loader_verified=True,
                                  old_private_guarded_or_impulse_parity_claimed=False,
                                  matched_product_gameplay_claimed=False,
                                  cross_host_runtime_status=profile["cross_host_status"])
            stages = [{"stage": stage, "rc": 0, "stdout_bytes": 0, "stderr_bytes": 0,
                       "stdout_sha256": self.pin(b"")[1], "stderr_sha256": self.pin(b"")[1]}
                      for stage in profile["stages"]]
            if bad_current == "source":
                authority["source"]["cofit_tree"] = "9" * 40
            elif bad_current == "owner":
                authority["owner"]["owner_tree"] = "9" * 40
            elif bad_current == "stages":
                stages.reverse()
        artifacts = [{"name": n, "size": self.pin(b)[0], "sha256": self.pin(b)[1], "elf": elf}
                     for n, b in sorted(files.items())]
        manifest = self.compact({"job": job, **authority, "artifacts": artifacts,
                                 "strict_stages": stages, **manifest_extra})
        archive = parent / name
        with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as tar:
            def item(name, raw, mode):
                member = tarfile.TarInfo(name)
                member.size = len(raw)
                member.mode = mode
                tar.addfile(member, BytesIO(raw))
            item("artifact-manifest.json", manifest, 0o600)
            for name, body in files.items():
                item(name, body, 0o755)
            if duplicate:
                item("pack-dev", files["pack-dev"], 0o755)
        archive_pin = self.pin(archive.read_bytes())
        side = (archive_pin[1] + "  " + archive.name + "\n").encode()
        side_path = archive.with_name(archive.name + ".sha256")
        side_path.write_bytes(side)
        external_obj = {
            "status": status, "job": job, "process_poll": 0, "sandbox_terminal_poll": 137,
            "private_archive_full_readback_verified": True, "private_sidecar_verified": True,
            "all_four_tar_members_independently_verified": True, "shared_ready": False,
            "candidate": {"bytes": archive_pin[0], "sha256": archive_pin[1],
                          "manifest_sha256": self.pin(manifest)[1], "artifacts": artifacts},
            **authority}
        if current:
            external_obj["candidate"].update(archive=archive.name, independent_restore_verified=True,
                                             sidecar_bytes=self.pin(side)[0], sidecar_sha256=self.pin(side)[1])
            external_obj["manifest"] = dict(zip(("bytes", "sha256"), self.pin(manifest)))
            external_obj["terminal"] = dict(zip(("bytes", "sha256"), profile["terminal"]))
            external_obj["stage_raw"] = {row["stage"] + "." + suffix: {
                "bytes": row[suffix + "_bytes"], "sha256": row[suffix + "_sha256"]}
                for row in stages for suffix in ("stdout", "stderr")}
            if bad_current == "stream":
                external_obj["stage_raw"]["inert-strict.stdout"]["sha256"] = "0" * 64
        external = self.compact(external_obj)
        ext = parent / "external-readback.json"
        ext.write_bytes(external)
        expected = {n: self.pin(f) for n, f in files.items()}
        if current:
            profile.update(archive=archive_pin, side=self.pin(side), manifest=self.pin(manifest),
                           external=self.pin(external), expected=expected)
            pins = {"_LINUX_COMMON_CURRENT": profile}
        else:
            pins = {"_LINUX_COMMON_ARCHIVE": archive_pin, "_LINUX_COMMON_SIDE": self.pin(side),
                    "_LINUX_COMMON_MANIFEST": self.pin(manifest),
                    "_LINUX_COMMON_EXTERNAL": self.pin(external), "_LINUX_COMMON_EXPECTED": expected}
        return archive, ext, pins, files

    def fake_run(self, argv, *, versions=True, **kwargs):
        # No real binary is executed; the output shape is that of the existing
        # actual loader/readelf evidence, with an optional missing version.
        if argv[1] == "-h":
            out = (f"Class: ELF64\nMachine: Advanced Micro Devices X86-64\n"
                   f"[Requesting program interpreter: {self.LOADER}]\n"
                   "(NEEDED) Shared library: [ld-linux-x86-64.so.2]\n"
                   "(NEEDED) Shared library: [libc.so.6]\n")
        elif argv[1] == "--verify":
            out = ""
        elif argv[1] == "--list":
            out = ("linux-vdso.so.1 (0x123)\n"
                   "libc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x123)\n"
                   + self.LOADER + " (0x123)\n")
        elif argv[1] == "-V":
            out = ("Version definition section '.gnu.version_d' contains 1 entry:\n"
                   "  Rev: 1 Flags: none Index: 1 Cnt: 1 Name: "
                   + ("GLIBC_2.34" if versions else "GLIBC_2.33") + "\n")
        else:
            self.fail("unexpected synthetic loader/readelf command")
        return SimpleNamespace(returncode=0, stdout=out.encode(), stderr=b"")

    def test_explicit_current_common_kit_restore_keeps_historical_default_and_source_gates(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t).resolve()
            archive, ext, pins, files = self.fixture(p, current=True)
            profile = pins["_LINUX_COMMON_CURRENT"]
            current = "1" * 40
            def object_id(root, ref):
                if ref in ("HEAD^{commit}", "base^{commit}"):
                    return current
                if ref == profile["compiled_tree"] + "^{tree}":
                    return profile["compiled_tree"]
                if ref.startswith(profile["compiled_tree"] + ":") or ref.startswith(current + ":"):
                    return "2" * 40
                self.fail("unexpected synthetic object query: " + ref)
            def git(root, *args):
                if "ls-files" in args:
                    return "".join("H 100644 " + "2" * 40 + " 0\t" + name + "\0"
                                   for name in ("engine", "api", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo"))
                if "status" in args:
                    return ""
                self.fail("unexpected synthetic Git query: " + repr(args))
            dest = p / "new-current"
            with (patch.multiple(verifier, **pins), patch.object(verifier.subprocess, "run", side_effect=self.fake_run) as run,
                  patch.object(verifier, "object_id", side_effect=object_id),
                  patch.object(verifier, "expect_engine") as owner,
                  patch.object(verifier, "checkout_engine", return_value={"root_head": current, "nested_head": profile["owner"]}),
                  patch.object(verifier, "check_engine_filters"), patch.object(verifier, "git", side_effect=git)):
                self.assertEqual(verifier._linux_common_profile(None)["job"], self.JOB)
                with self.assertRaisesRegex(ValueError, "unknown explicit Linux common kit"):
                    verifier.restore_verified_linux_common(p, archive, ext, p / "unknown", kit="unknown")
                with self.assertRaisesRegex(ValueError, "exact named archive"):
                    verifier.restore_verified_linux_common(p, archive, ext, p / "historical-default")
                run.assert_not_called()
                result = verifier.restore_verified_linux_common(p, archive, ext, dest,
                                                                 source_base="base", kit=profile["job"])
                owner.assert_called_once_with(p, current, profile["owner"])
                self.assertEqual(run.call_count, 12)
            self.assertEqual(result["linux_common_kit"], profile["job"])
            self.assertTrue(result["source"]["source_compatible"])
            self.assertEqual(result["source"]["compiled_tree"], profile["compiled_tree"])
            self.assertFalse(result["shared_ready"])
            self.assertFalse(result["runtime_ready"])
            self.assertEqual(result["gameplay"], "not_run")
            for name, body in files.items():
                self.assertEqual((dest / name).read_bytes(), body)
            self.assertFalse((p / "unknown").exists())
            self.assertFalse((p / "historical-default").exists())
            self.assertEqual((dest / "cross-host-restore-receipt.json").read_bytes(), self.compact(result))

    def test_explicit_current_common_rejects_changed_source_owner_stages_and_raw_stream(self):
        for problem in ("source", "owner", "stages", "stream"):
            with self.subTest(problem=problem), tempfile.TemporaryDirectory() as t:
                p = Path(t).resolve()
                archive, ext, pins, _ = self.fixture(p, current=True, bad_current=problem)
                with (patch.multiple(verifier, **pins), patch.object(verifier.subprocess, "run") as run):
                    with self.assertRaisesRegex(ValueError, "exact common restore failed: exact_four_members"):
                        verifier.restore_verified_linux_common(p, archive, ext, p / "not-published",
                                                               kit=pins["_LINUX_COMMON_CURRENT"]["job"])
                    run.assert_not_called()
                self.assertFalse((p / "not-published").exists())
                self.assertEqual(list(p.glob(".common-restore-*")), [])

    def test_explicit_current_common_remote_reads_only_exact_copied_three_files(self):
        import port_stock_inputs as stock

        class FakeVolume:
            object_id = "vo-approved000"
            def __init__(self, blobs):
                self.blobs, self.reads = blobs, []
            def read_file(self, path):
                self.reads.append(path)
                return iter([self.blobs[path]])

        with tempfile.TemporaryDirectory() as t:
            p = Path(t).resolve()
            archive, ext, pins, _ = self.fixture(p, current=True)
            profile = pins["_LINUX_COMMON_CURRENT"]
            side = archive.with_name(archive.name + ".sha256")
            remote = {"/" + profile["remote_external"]: ext.read_bytes(),
                      "/" + profile["remote_prefix"] + side.name: side.read_bytes(),
                      "/" + profile["remote_prefix"] + archive.name: archive.read_bytes()}
            v = FakeVolume(remote)
            with (patch.multiple(verifier, **pins),
                  patch.object(stock, "_stock_modal_env") as env):
                for key, volume in (("unknown", profile["remote_volume"]), (profile["job"], "other")):
                    with self.assertRaises(ValueError):
                        verifier.restore_verified_linux_common_modal(
                            p, p / "pre-sdk", volume=volume, profile="selected", workspace="expected",
                            volume_id=v.object_id, kit=key)
                env.assert_not_called()
                self.assertFalse((p / "pre-sdk").exists())
            with (patch.multiple(verifier, **pins),
                  patch.object(stock, "_stock_modal_volume", return_value=(v, FileNotFoundError)) as hydrate):
                with self.assertRaisesRegex(ValueError, "unknown explicit Linux common kit"):
                    verifier._linux_common_modal_child(p / "unknown", profile["remote_volume"], "expected",
                                                       v.object_id, "unknown")
                with self.assertRaisesRegex(ValueError, "exact existing private volume name"):
                    verifier._linux_common_modal_child(p / "wrong-name", "other", "expected", v.object_id, profile["job"])
                hydrate.assert_not_called()
                self.assertFalse((p / "unknown").exists())
                self.assertFalse((p / "wrong-name").exists())
                result = verifier._linux_common_modal_child(p / "exact", profile["remote_volume"], "expected",
                                                          v.object_id, profile["job"])
                self.assertTrue(result["exact_private_readback"])
                self.assertEqual(v.reads, list(remote))
                self.assertEqual((p / "exact" / archive.name).read_bytes(), archive.read_bytes())
                self.assertEqual((p / "exact" / "external-readback.json").read_bytes(), ext.read_bytes())
                v.reads.clear()
                v.blobs["/" + profile["remote_prefix"] + side.name] = b"x" * len(side.read_bytes())
                with self.assertRaises(ValueError):
                    verifier._linux_common_modal_child(p / "wrong-side", profile["remote_volume"], "expected",
                                                       v.object_id, profile["job"])
                self.assertEqual(v.reads, list(remote)[:2])

    def test_exact_inert_common_restore_does_not_claim_source_or_gameplay(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t).resolve()
            archive, ext, pins, files = self.fixture(p)
            dest = p / "new-private-common"
            with (patch.multiple(verifier, **pins),
                  patch.object(verifier.subprocess, "run", side_effect=self.fake_run) as run):
                result = verifier.restore_verified_linux_common(p, archive, ext, dest)
                self.assertEqual(run.call_count, 12)
                with self.assertRaisesRegex(ValueError, "new canonical private output"):
                    verifier.restore_verified_linux_common(p, archive, ext, dest)
            self.assertEqual(result["outcome"], "restored_elf_compatible")
            self.assertTrue(result["all_three_binary_pins"])
            self.assertTrue(result["all_required_versions_present"])
            self.assertFalse(result["source"]["source_compatible"])
            self.assertFalse(result["shared_ready"])
            self.assertFalse(result["runtime_ready"])
            self.assertEqual(result["gameplay"], "not_run")
            self.assertEqual(stat.S_IMODE(dest.stat().st_mode), 0o700)
            for name, body in files.items():
                self.assertEqual((dest / name).read_bytes(), body)
                self.assertEqual(stat.S_IMODE((dest / name).stat().st_mode), 0o755)
            self.assertEqual((dest / "cross-host-restore-receipt.json").read_bytes(), self.compact(result))

    def test_exact_common_refuses_wrong_sidecar_duplicate_and_missing_elf_version(self):
        for problem in ("sidecar", "duplicate", "version"):
            with self.subTest(problem=problem), tempfile.TemporaryDirectory() as t:
                p = Path(t).resolve()
                archive, ext, pins, _ = self.fixture(p, duplicate=problem == "duplicate")
                if problem == "sidecar":
                    side = archive.with_name(archive.name + ".sha256")
                    body = side.read_bytes()
                    side.write_bytes((b"0" if body[:1] != b"0" else b"1") + body[1:])
                dest = p / "not-published"
                with (patch.multiple(verifier, **pins),
                      patch.object(verifier.subprocess, "run",
                                   side_effect=lambda argv, **kw: self.fake_run(argv, versions=False, **kw)) as run):
                    phase = {"sidecar": "private_archive", "duplicate": "exact_four_members",
                             "version": "cross_host_elf"}[problem]
                    with self.assertRaisesRegex(ValueError, "exact common restore failed: " + phase):
                        verifier.restore_verified_linux_common(p, archive, ext, dest)
                    if problem != "version":
                        run.assert_not_called()
                self.assertFalse(dest.exists())
                self.assertEqual(list(p.glob(".common-restore-*")), [])

    def test_exact_common_refuses_public_parent_without_chmod_or_subprocess(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t).resolve()
            archive, ext, pins, _ = self.fixture(p)
            p.chmod(0o755)
            dest = p / "not-published"
            with (patch.multiple(verifier, **pins),
                  patch.object(verifier.subprocess, "run") as run):
                with self.assertRaisesRegex(ValueError, "owner-private canonical Linux common parent"):
                    verifier.restore_verified_linux_common(p, archive, ext, dest)
                run.assert_not_called()
            self.assertEqual(stat.S_IMODE(p.stat().st_mode), 0o755)
            self.assertFalse(dest.exists())

    def test_common_remote_child_requires_exact_volume_and_three_pinned_private_reads(self):
        import port_stock_inputs as stock

        class FakeVolume:
            object_id = "vo-approved000"
            def __init__(self, blobs):
                self.blobs, self.reads = blobs, []
            def read_file(self, path):
                self.reads.append(path)
                return iter([self.blobs[path]])

        with tempfile.TemporaryDirectory() as t:
            p = Path(t).resolve()
            archive, ext, pins, _ = self.fixture(p)
            prefix = "/recovery-jobs/" + self.JOB + "/"
            kit = prefix + self.JOB + "/"
            side = archive.with_name(archive.name + ".sha256")
            blobs = {prefix + "sandbox-terminal-external-readback.json": ext.read_bytes(),
                     kit + side.name: side.read_bytes(), kit + archive.name: archive.read_bytes()}
            v = FakeVolume(blobs)
            with patch.multiple(verifier, **pins), patch.object(stock, "_stock_modal_volume", return_value=(v, FileNotFoundError)):
                with self.assertRaisesRegex(ValueError, "volume identity"):
                    verifier._linux_common_modal_child(p / "wrong-identity", "private", "expected", "vo-other000")
                self.assertEqual(v.reads, [])
                got = verifier._linux_common_modal_child(p / "exact", "private", "expected", v.object_id)
                self.assertEqual(v.reads, list(blobs))
                self.assertTrue(got["identity_verified"] and got["exact_private_readback"])
                self.assertEqual((p / "exact" / archive.name).read_bytes(), archive.read_bytes())
                self.assertEqual((p / "exact" / "external-readback.json").read_bytes(), ext.read_bytes())
                v.blobs[kit + side.name] = b"x" * len(side.read_bytes())
                v.reads.clear()
                with self.assertRaises(ValueError):
                    verifier._linux_common_modal_child(p / "wrong-side", "private", "expected", v.object_id)
                self.assertEqual(v.reads, [prefix + "sandbox-terminal-external-readback.json", kit + side.name])

    def test_common_source_refuses_effective_root_clean_process_filter_before_status(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_common_root_filters)

    def _exercise_common_root_filters(self, parent):
        root = parent / "checkout"
        root.mkdir()
        subprocess.check_output(["git", "init", "-q"], cwd=root)
        private = parent / "private"
        private.mkdir(mode=0o700)
        archive, ext, pins, _ = self.fixture(private)
        current = "a" * 40

        def object_id(repo, ref):
            if ref in ("HEAD^{commit}", "base^{commit}"):
                return current
            if ref == self.COMPILE_TREE + "^{tree}":
                return self.COMPILE_TREE
            if ref.startswith(self.COMPILE_TREE + ":") or ref.startswith(current + ":"):
                return "b" * 40
            self.fail("unexpected synthetic object query: " + ref)

        for kind in ("clean", "process"):
            with self.subTest(filter=kind):
                key = "filter.synthetic." + kind
                # Inert fixture config only, never execute this command.
                subprocess.check_output(["git", "config", key, "inert-receipt-filter-never-run"], cwd=root)
                dest = private / ("not-published-" + kind)
                with (patch.multiple(verifier, **pins),
                      patch.object(verifier, "object_id", side_effect=object_id),
                      patch.object(verifier, "expect_engine"),
                      patch.object(verifier, "checkout_engine") as nested,
                      patch.object(verifier, "git", side_effect=AssertionError("must refuse before checkout status")) as calls,
                      self.assertRaisesRegex(ValueError, "root clean/process filters need review")):
                    verifier.restore_verified_linux_common(root, archive, ext, dest, source_base="base")
                nested.assert_not_called()
                calls.assert_not_called()
                self.assertFalse(dest.exists())
                self.assertEqual(list(private.glob(".common-restore-*")), [])
                subprocess.check_output(["git", "config", "--unset", key], cwd=root)

    def test_matching_common_source_accepts_exact_tree_owner_fixture_and_visible_clean_index_only(self):
        current, root_pin, fixture_pin = "a" * 40, "b" * 40, "c" * 40
        fixture_path = "tests/fixtures/owned-code/scenario.txt"
        extra = {"path": fixture_path, "blob": fixture_pin, "bytes": 5, "sha256": "d" * 64}
        relevant = ("engine", "api", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo", fixture_path)

        def object_id(root, ref):
            if ref in ("HEAD^{commit}", "base^{commit}"):
                return current
            if ref == self.COMPILE_TREE + "^{tree}":
                return self.COMPILE_TREE
            if ref == current + ":" + fixture_path:
                return fixture_pin
            if ref.startswith(self.COMPILE_TREE + ":") or ref.startswith(current + ":"):
                return root_pin
            self.fail("unexpected synthetic object query: " + ref)

        for flag, index_stage in (("H", "0"), ("S", "0"), ("h", "0"), ("H", "1")):
            with self.subTest(flag=flag, index_stage=index_stage), tempfile.TemporaryDirectory() as t:
                p = Path(t).resolve()
                archive, ext, pins, _ = self.fixture(p, extra_rows=[extra])
                dest = p / "new-common-source"

                def git(root, *args):
                    if "ls-files" in args:
                        self.assertEqual(args[args.index("--")+1:], relevant)
                        return (f"H 100644 {root_pin} 0\tengine/Cargo.toml\0"
                                f"{flag} 100644 {fixture_pin} {index_stage}\t{fixture_path}\0")
                    if "status" in args:
                        self.assertEqual(args[args.index("--")+1:], relevant)
                        self.assertIn("--ignore-submodules=none", args)
                        self.assertEqual((flag, index_stage), ("H", "0"))
                        return ""
                    self.fail("unexpected synthetic source Git command: " + str(args))

                with (patch.multiple(verifier, **pins),
                      patch.object(verifier, "object_id", side_effect=object_id),
                      patch.object(verifier, "expect_engine") as engine,
                      patch.object(verifier, "check_engine_filters") as filters,
                      patch.object(verifier, "checkout_engine", return_value={"root_head": current, "nested_head": self.OWNER}) as nested,
                      patch.object(verifier, "git", side_effect=git) as status,
                      patch.object(verifier.subprocess, "run", side_effect=self.fake_run) as run):
                    if (flag, index_stage)==("H", "0"):
                        result = verifier.restore_verified_linux_common(p, archive, ext, dest, source_base="base")
                        self.assertTrue(result["source"]["source_compatible"])
                        self.assertEqual(result["source"]["base"], current)
                        self.assertEqual(result["source"]["compiled_tree"], self.COMPILE_TREE)
                        self.assertEqual(result["source"]["owner"], self.OWNER)
                        self.assertEqual(result["source"]["pins"], {n: root_pin for n in relevant[:-1]})
                        self.assertFalse(result["shared_ready"])
                        self.assertFalse(result["runtime_ready"])
                        self.assertEqual(result["gameplay"], "not_run")
                        self.assertEqual(run.call_count, 12)
                        self.assertTrue(dest.exists())
                        self.assertEqual(status.call_count, 2)
                    else:
                        with self.assertRaisesRegex(ValueError, "exact common restore failed: source_custody"):
                            verifier.restore_verified_linux_common(p, archive, ext, dest, source_base="base")
                        run.assert_not_called()
                        self.assertFalse(dest.exists())
                        self.assertEqual(status.call_count, 1)
                engine.assert_called_once_with(p, current, self.OWNER)
                filters.assert_called_once_with(p, label="root")
                nested.assert_called_once_with(p)

    def test_matching_raw_common_never_accepts_changed_current_api_as_compatible(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t).resolve()
            archive, ext, pins, _ = self.fixture(p)
            current, compiled_pin, changed_pin = "a" * 40, "b" * 40, "c" * 40

            def object_id(root, ref):
                if ref in ("HEAD^{commit}", "base^{commit}"):
                    return current
                if ref == self.COMPILE_TREE + "^{tree}":
                    return self.COMPILE_TREE
                if ref.startswith(self.COMPILE_TREE + ":"):
                    return compiled_pin
                if ref == current + ":api":
                    return changed_pin
                if ref.startswith(current + ":"):
                    return compiled_pin
                self.fail("unexpected synthetic object query: " + ref)

            dest = p / "not-published"
            with (patch.multiple(verifier, **pins),
                  patch.object(verifier, "object_id", side_effect=object_id),
                  patch.object(verifier.subprocess, "run") as run):
                with self.assertRaisesRegex(ValueError, "Git fingerprint mismatch"):
                    verifier.restore_verified_linux_common(p, archive, ext, dest, source_base="base")
                run.assert_not_called()
            self.assertFalse(dest.exists())
            self.assertEqual(list(p.glob(".common-restore-*")), [])


if __name__ == "__main__":
    unittest.main()
