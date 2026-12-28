"""Deterministic tests; no build, service, or real artifact is needed."""
import errno
import hashlib
from io import BytesIO
import os
from pathlib import Path
import stat
import subprocess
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


if __name__ == "__main__":
    unittest.main()
