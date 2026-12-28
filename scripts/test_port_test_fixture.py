"""Pure path/metadata controls for the warm javac helper cache."""

import hashlib
import stat
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

import port_test_fixture as fixture


UID = 1234
TEMP = Path("/fixture/temp")
ROOT = TEMP / f"mmc-warm-javac-cache-{UID}"
ENTRY = ROOT / "daemon-example"
READY = ENTRY / ".ready"
CLASS = ENTRY / "WarmJavacDaemon.class"
CLASS_BYTES = b"synthetic class bytes"
MARKER_BYTES = hashlib.sha256(CLASS_BYTES).hexdigest().encode("ascii") + b"\n"


def node(mode, *, uid=UID, links=1, size=0, mtime=1):
    return SimpleNamespace(st_mode=mode, st_uid=uid, st_nlink=links, st_size=size, st_mtime_ns=mtime)


def missing_unless_known(nodes):
    def get(path):
        if path not in nodes:
            raise FileNotFoundError(str(path))
        return nodes[path]
    return get


class WarmDaemonCacheTrust(unittest.TestCase):
    def parent_nodes(self):
        return {
            TEMP: node(stat.S_IFDIR | 0o1777, uid=0),
            **{p: node(stat.S_IFDIR | 0o755, uid=0) for p in TEMP.parents},
        }

    def entry_nodes(self):
        return {
            ENTRY: node(stat.S_IFDIR | 0o700),
            READY: node(stat.S_IFREG | 0o644, size=len(MARKER_BYTES)),
            CLASS: node(stat.S_IFREG | 0o644, size=len(CLASS_BYTES)),
        }

    def test_shared_root_checks_actual_ancestry_and_private_existing_root(self):
        nodes = {**self.parent_nodes(), ROOT: node(stat.S_IFDIR | 0o700)}
        with mock.patch.object(Path, "resolve", return_value=TEMP), \
                mock.patch.object(Path, "lstat", autospec=True, side_effect=missing_unless_known(nodes)), \
                mock.patch.object(Path, "mkdir") as make:
            self.assertEqual(fixture._shared_daemon_cache_root(TEMP, UID), ROOT)
            for bad in (
                node(stat.S_IFDIR | 0o700, uid=UID + 1),
                node(stat.S_IFDIR | 0o705),
                node(stat.S_IFLNK | 0o777),
                node(stat.S_IFREG | 0o600),
            ):
                with self.subTest(bad=bad):
                    nodes[ROOT] = bad
                    self.assertIsNone(fixture._shared_daemon_cache_root(TEMP, UID))
            nodes[ROOT] = node(stat.S_IFDIR | 0o700)
            for bad in (
                node(stat.S_IFDIR | 0o777, uid=0),
                node(stat.S_IFDIR | 0o1777, uid=UID + 1),
                node(stat.S_IFLNK | 0o777, uid=0),
            ):
                with self.subTest(parent=bad):
                    nodes[TEMP] = bad
                    self.assertIsNone(fixture._shared_daemon_cache_root(TEMP, UID))
            nodes[TEMP] = self.parent_nodes()[TEMP]
            ancestor = TEMP.parent
            nodes[ancestor] = node(stat.S_IFDIR | 0o777, uid=0)
            self.assertIsNone(fixture._shared_daemon_cache_root(TEMP, UID))
            make.assert_not_called()
        with mock.patch.object(Path, "resolve", side_effect=AssertionError("unexpected filesystem inspection")):
            self.assertIsNone(fixture._shared_daemon_cache_root(TEMP, None))

    def test_missing_root_is_created_without_parent_creation_and_rechecked(self):
        nodes = self.parent_nodes()

        def make(path, **kwargs):
            self.assertEqual(path, ROOT)
            self.assertEqual(kwargs, {"mode": 0o700})
            nodes[path] = node(stat.S_IFDIR | 0o700)

        with mock.patch.object(Path, "resolve", return_value=TEMP), \
                mock.patch.object(Path, "lstat", autospec=True, side_effect=missing_unless_known(nodes)), \
                mock.patch.object(Path, "mkdir", autospec=True, side_effect=make) as mkdir:
            self.assertEqual(fixture._shared_daemon_cache_root(TEMP, UID), ROOT)
            mkdir.assert_called_once_with(ROOT, mode=0o700)

    def test_valid_entry_only_reads_owned_regular_single_link_payloads(self):
        nodes = self.entry_nodes()
        contents = {READY: MARKER_BYTES, CLASS: CLASS_BYTES}
        with mock.patch.object(Path, "lstat", autospec=True, side_effect=missing_unless_known(nodes)), \
                mock.patch.object(Path, "iterdir", return_value=iter((READY, CLASS))), \
                mock.patch.object(Path, "read_bytes", autospec=True, side_effect=contents.__getitem__) as read:
            self.assertEqual(fixture._daemon_cache_entry_state(ENTRY, UID), "ready")
            self.assertEqual(read.call_args_list, [mock.call(CLASS), mock.call(READY)])

    def test_unsafe_or_missing_existing_entries_never_read_payloads(self):
        for path, bad in (
            (ENTRY, node(stat.S_IFLNK | 0o777)),
            (ENTRY, node(stat.S_IFDIR | 0o750)),
            (ENTRY, node(stat.S_IFDIR | 0o700, uid=UID + 1)),
            (READY, node(stat.S_IFLNK | 0o777)),
            (READY, node(stat.S_IFREG | 0o644, uid=UID + 1, size=65)),
            (READY, node(stat.S_IFREG | 0o666, size=65)),
            (READY, node(stat.S_IFREG | 0o644, links=2, size=65)),
            (CLASS, node(stat.S_IFLNK | 0o777)),
            (CLASS, node(stat.S_IFREG | 0o644, uid=UID + 1, size=1)),
            (CLASS, node(stat.S_IFREG | 0o666, size=1)),
            (CLASS, node(stat.S_IFREG | 0o644, links=2, size=1)),
            (CLASS, node(stat.S_IFREG | 0o644, size=1024 * 1024 + 1)),
        ):
            with self.subTest(path=path, bad=bad):
                nodes = {**self.entry_nodes(), path: bad}
                with mock.patch.object(Path, "lstat", autospec=True, side_effect=missing_unless_known(nodes)), \
                        mock.patch.object(Path, "iterdir", return_value=iter((READY, CLASS))) as children, \
                        mock.patch.object(Path, "read_bytes") as read:
                    self.assertEqual(fixture._daemon_cache_entry_state(ENTRY, UID), "unsafe")
                    read.assert_not_called()
                    if path == ENTRY:
                        children.assert_not_called()
        with mock.patch.object(Path, "lstat", side_effect=FileNotFoundError), \
                mock.patch.object(Path, "iterdir") as children, mock.patch.object(Path, "read_bytes") as read:
            self.assertEqual(fixture._daemon_cache_entry_state(ENTRY, UID), "missing")
            children.assert_not_called()
            read.assert_not_called()

    def test_extra_children_or_corrupt_marker_never_qualify(self):
        nodes = self.entry_nodes()
        with mock.patch.object(Path, "lstat", autospec=True, side_effect=missing_unless_known(nodes)), \
                mock.patch.object(Path, "iterdir", return_value=iter((READY, CLASS, ENTRY / "extra.class"))), \
                mock.patch.object(Path, "read_bytes") as read:
            self.assertEqual(fixture._daemon_cache_entry_state(ENTRY, UID), "unsafe")
            read.assert_not_called()
        with mock.patch.object(Path, "lstat", autospec=True, side_effect=missing_unless_known(nodes)), \
                mock.patch.object(Path, "iterdir", return_value=iter((READY, CLASS))), \
                mock.patch.object(Path, "read_bytes", autospec=True,
                                  side_effect={READY: b"0" * 64 + b"\n", CLASS: CLASS_BYTES}.__getitem__):
            self.assertEqual(fixture._daemon_cache_entry_state(ENTRY, UID), "unsafe")

    def test_unverified_or_unsafe_cache_uses_private_fallback_without_staging(self):
        pool = fixture._WarmJavacPool()
        fallback = Path("/fixture/private")
        for uid, root in ((None, None), (UID, None), (UID, ROOT)):
            with self.subTest(uid=uid, root=root), \
                    mock.patch.object(fixture, "_effective_cache_uid", return_value=uid), \
                    mock.patch.object(fixture, "_shared_daemon_cache_root", return_value=root), \
                    mock.patch.object(fixture.tempfile, "gettempdir", return_value=str(TEMP)), \
                    mock.patch.object(fixture, "_daemon_cache_entry_state", return_value="unsafe"), \
                    mock.patch.object(fixture.shutil, "which", return_value="/fixture/javac"), \
                    mock.patch.object(Path, "resolve", return_value=Path("/fixture/javac")), \
                    mock.patch.object(Path, "stat", return_value=node(stat.S_IFREG | 0o755)), \
                    mock.patch.object(fixture.tempfile, "mkdtemp") as stage, \
                    mock.patch.object(fixture.subprocess, "run") as run, \
                    mock.patch.object(pool, "_private_daemon_dir", return_value=fallback) as private:
                self.assertEqual(pool._compiled_daemon_dir(), fallback)
                private.assert_called_once_with()
                stage.assert_not_called()
                run.assert_not_called()

    def test_atomic_publish_and_competing_entry_use_only_validated_class(self):
        pool = fixture._WarmJavacPool()
        stage = ROOT / ".tmp-daemon-fixture"
        compiler = Path("/fixture/javac")
        fp = f"{compiler}:0:1"
        digest = hashlib.sha256(f"v2\0{fp}\0{fixture._WARM_JAVAC_SOURCE}".encode("utf-8")).hexdigest()[:24]
        expected = ROOT / f"daemon-{digest}"
        fallback = Path("/fixture/private")
        for states, publish, race, use_fallback in (
            (["ready"], False, False, False),
            (["missing", "ready", "missing", "ready"], True, False, False),
            (["missing", "ready", "ready"], False, False, False),
            (["missing", "ready", "missing", "ready"], True, True, False),
            (["missing", "ready", "unsafe"], False, False, True),
        ):
            with self.subTest(states=states, race=race), \
                    mock.patch.object(fixture, "_effective_cache_uid", return_value=UID), \
                    mock.patch.object(fixture, "_shared_daemon_cache_root", return_value=ROOT), \
                    mock.patch.object(fixture.tempfile, "gettempdir", return_value=str(TEMP)), \
                    mock.patch.object(fixture, "_daemon_cache_entry_state", side_effect=states) as validate, \
                    mock.patch.object(fixture.shutil, "which", return_value=str(compiler)), \
                    mock.patch.object(Path, "resolve", return_value=compiler), \
                    mock.patch.object(Path, "stat", return_value=node(stat.S_IFREG | 0o755)), \
                    mock.patch.object(Path, "lstat", return_value=node(stat.S_IFREG | 0o644)), \
                    mock.patch.object(Path, "write_text") as write, \
                    mock.patch.object(Path, "read_bytes", return_value=CLASS_BYTES), \
                    mock.patch.object(Path, "unlink") as unlink, \
                    mock.patch.object(fixture.tempfile, "mkdtemp", return_value=str(stage)) as mkdtemp, \
                    mock.patch.object(fixture.subprocess, "run") as run, \
                    mock.patch.object(fixture.os, "replace", side_effect=OSError if race else None) as replace, \
                    mock.patch.object(fixture.shutil, "rmtree") as cleanup, \
                    mock.patch.object(pool, "_private_daemon_dir", return_value=fallback) as private:
                self.assertEqual(pool._compiled_daemon_dir(), fallback if use_fallback else expected)
                self.assertEqual(validate.call_args_list[0], mock.call(expected, UID))
                if use_fallback:
                    private.assert_called_once_with()
                else:
                    private.assert_not_called()
                if states == ["ready"]:
                    mkdtemp.assert_not_called()
                    run.assert_not_called()
                    write.assert_not_called()
                    unlink.assert_not_called()
                    cleanup.assert_not_called()
                else:
                    mkdtemp.assert_called_once_with(prefix=".tmp-daemon-", dir=ROOT)
                    run.assert_called_once()
                    self.assertEqual(write.call_count, 2)
                    self.assertEqual(write.call_args, mock.call(MARKER_BYTES.decode("ascii"), encoding="ascii"))
                    unlink.assert_called_once_with()
                if publish:
                    replace.assert_called_once_with(stage, expected)
                    if race:
                        cleanup.assert_called_once_with(stage, ignore_errors=True)
                    else:
                        cleanup.assert_not_called()
                else:
                    replace.assert_not_called()
                    if states != ["ready"]:
                        cleanup.assert_called_once_with(stage, ignore_errors=True)


    def test_posix_private_fallback_never_launches_under_untrusted_ancestry(self):
        if fixture.os.name != "posix":
            self.skipTest("POSIX ancestry policy")
        pool = fixture._WarmJavacPool()
        trusted = Path("/verified")
        private_path = trusted / "random"
        directory = SimpleNamespace(name=str(private_path))
        with mock.patch.object(fixture, "_effective_cache_uid", return_value=UID), \
                mock.patch.object(fixture.tempfile, "gettempdir", return_value=str(TEMP)), \
                mock.patch.object(fixture, "_trusted_temp_directory", side_effect=(None, trusted)) as parent, \
                mock.patch.object(fixture.tempfile, "TemporaryDirectory", return_value=directory) as temp, \
                mock.patch.object(Path, "write_text"), \
                mock.patch.object(Path, "lstat", return_value=node(stat.S_IFREG | 0o644, size=1)), \
                mock.patch.object(fixture.subprocess, "run") as run:
            self.assertEqual(pool._private_daemon_dir(), private_path)
            self.assertEqual(parent.call_args_list, [mock.call(TEMP, UID), mock.call(Path("/tmp"), UID)])
            temp.assert_called_once_with(prefix="mmc-warm-javac-", dir=trusted)
            run.assert_called_once()
        pool = fixture._WarmJavacPool()
        with mock.patch.object(fixture, "_effective_cache_uid", return_value=UID), \
                mock.patch.object(fixture.tempfile, "gettempdir", return_value=str(TEMP)), \
                mock.patch.object(fixture, "_trusted_temp_directory", return_value=None), \
                mock.patch.object(fixture.tempfile, "TemporaryDirectory") as temp, \
                mock.patch.object(fixture.subprocess, "run") as run:
            with self.assertRaises(OSError):
                pool._private_daemon_dir()
            temp.assert_not_called()
            run.assert_not_called()


    def test_failed_private_helper_is_cleaned_before_a_fresh_attempt(self):
        pool = fixture._WarmJavacPool()
        trusted = Path("/verified")
        first, second = trusted / "first", trusted / "second"
        failed = SimpleNamespace(name=str(first), cleanup=mock.Mock())
        valid = SimpleNamespace(name=str(second), cleanup=mock.Mock())
        failure = fixture.subprocess.CalledProcessError(1, ["javac"])
        with mock.patch.object(fixture, "_effective_cache_uid", return_value=UID), \
                mock.patch.object(fixture.tempfile, "gettempdir", return_value=str(TEMP)), \
                mock.patch.object(fixture, "_trusted_temp_directory", return_value=trusted), \
                mock.patch.object(fixture.tempfile, "TemporaryDirectory", side_effect=(failed, valid)) as temp, \
                mock.patch.object(Path, "write_text"), \
                mock.patch.object(Path, "lstat", return_value=node(stat.S_IFREG | 0o644, size=1)), \
                mock.patch.object(fixture.subprocess, "run", side_effect=(failure, None)) as run:
            with self.assertRaises(fixture.subprocess.CalledProcessError):
                pool._private_daemon_dir()
            self.assertIsNone(pool._helper_dir)
            failed.cleanup.assert_called_once_with()
            self.assertEqual(pool._private_daemon_dir(), second)
            self.assertIs(pool._helper_dir, valid)
            self.assertEqual(pool._private_daemon_dir(), second)
            self.assertEqual(temp.call_count, 2)
            self.assertEqual(run.call_count, 2)
            valid.cleanup.assert_not_called()

    def test_unqualified_private_class_is_cleaned_and_never_retained(self):
        for bad in (
            node(stat.S_IFLNK | 0o777, size=1),
            node(stat.S_IFREG | 0o644, size=0),
            node(stat.S_IFREG | 0o644, size=1, uid=UID + 1),
            node(stat.S_IFREG | 0o666, size=1),
            node(stat.S_IFREG | 0o644, links=2, size=1),
        ):
            with self.subTest(bad=bad):
                pool = fixture._WarmJavacPool()
                helper = SimpleNamespace(name="/fixture/private", cleanup=mock.Mock())
                with mock.patch.object(fixture, "_effective_cache_uid", return_value=UID), \
                        mock.patch.object(fixture.tempfile, "gettempdir", return_value=str(TEMP)), \
                        mock.patch.object(fixture, "_trusted_temp_directory", return_value=TEMP), \
                        mock.patch.object(fixture.tempfile, "TemporaryDirectory", return_value=helper), \
                        mock.patch.object(Path, "write_text"), \
                        mock.patch.object(Path, "lstat", return_value=bad), \
                        mock.patch.object(fixture.subprocess, "run"):
                    with self.assertRaises(OSError):
                        pool._private_daemon_dir()
                    self.assertIsNone(pool._helper_dir)
                    helper.cleanup.assert_called_once_with()


if __name__ == "__main__":
    unittest.main()
