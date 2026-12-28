import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import port_classfile


class TestPortReaderCache(unittest.TestCase):
    def setUp(self):
        port_classfile._compiled_reader.cache_clear()
        port_classfile._resolve_jdk_tool.cache_clear()

    def tearDown(self):
        port_classfile._compiled_reader.cache_clear()
        port_classfile._resolve_jdk_tool.cache_clear()

    def test_persistent_cache_hits_across_cache_clear(self):
        with tempfile.TemporaryDirectory() as tmp:
            calls = []

            def fake_run(cmd, capture_output=True, timeout=90):
                calls.append(cmd)
                out_dir = Path(cmd[cmd.index("-d") + 1])
                (out_dir / "SampleReader.class").write_bytes(b"\xca\xfe\xba\xbe")
                return subprocess.CompletedProcess(cmd, 0, b"", b"")

            env = {"MMC_PORT_READER_CACHE_DIR": tmp}
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(port_classfile.subprocess, "run", side_effect=fake_run), \
                 mock.patch.object(port_classfile, "_javac_fingerprint", return_value="jdk25-test"):
                os.environ.pop("MMC_PORT_NO_READER_CACHE", None)
                first = port_classfile._compiled_reader("SampleReader", b"class SampleReader {}")
                self.assertEqual(len(calls), 1)
                self.assertTrue((Path(first) / "SampleReader.class").is_file())
                self.assertTrue((Path(first) / ".ready").is_file())

                # Simulate a fresh Python process by clearing the in-memory LRU cache.
                port_classfile._compiled_reader.cache_clear()
                second = port_classfile._compiled_reader("SampleReader", b"class SampleReader {}")
                self.assertEqual(first, second)
                self.assertEqual(len(calls), 1, "expected persistent disk cache hit without calling javac")

                # Changing source bytes invalidates the cache key.
                port_classfile._compiled_reader.cache_clear()
                third = port_classfile._compiled_reader("SampleReader", b"class SampleReader { int x; }")
                self.assertNotEqual(first, third)
                self.assertEqual(len(calls), 2)

    def test_opt_out_bypasses_persistent_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            calls = []

            def fake_run(cmd, capture_output=True, timeout=90):
                calls.append(cmd)
                out_dir = Path(cmd[cmd.index("-d") + 1])
                (out_dir / "OptOutReader.class").write_bytes(b"\xca\xfe\xba\xbe")
                return subprocess.CompletedProcess(cmd, 0, b"", b"")

            env = {"MMC_PORT_READER_CACHE_DIR": tmp, "MMC_PORT_NO_READER_CACHE": "1"}
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(port_classfile.subprocess, "run", side_effect=fake_run):
                first = port_classfile._compiled_reader("OptOutReader", b"class OptOutReader {}")
                self.assertEqual(len(calls), 1)
                self.assertFalse(Path(first).is_relative_to(Path(tmp)))

                port_classfile._compiled_reader.cache_clear()
                second = port_classfile._compiled_reader("OptOutReader", b"class OptOutReader {}")
                self.assertNotEqual(first, second)
                self.assertEqual(len(calls), 2)

    def test_failed_javac_does_not_leave_ready_cache_entry(self):
        with tempfile.TemporaryDirectory() as tmp:
            def fake_fail(cmd, capture_output=True, timeout=90):
                return subprocess.CompletedProcess(cmd, 1, b"", b"syntax error")

            env = {"MMC_PORT_READER_CACHE_DIR": tmp}
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(port_classfile.subprocess, "run", side_effect=fake_fail), \
                 mock.patch.object(port_classfile, "_javac_fingerprint", return_value="jdk25-test"):
                os.environ.pop("MMC_PORT_NO_READER_CACHE", None)
                with self.assertRaises(ValueError):
                    port_classfile._compiled_reader("BrokenReader", b"class BrokenReader {")
                self.assertEqual(list(Path(tmp).iterdir()), [])



    def test_resolve_jdk_tool_falls_back_to_cached_jdk(self):
        import os
        import tempfile
        import unittest.mock as mock
        from pathlib import Path
        import port_classfile

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            leaf = "javac.exe" if os.name == "nt" else "javac"
            fake_javac = root / "cache" / "jdk-25.0.5+8" / "bin" / leaf
            fake_javac.parent.mkdir(parents=True)
            fake_javac.write_bytes(b"#!/bin/sh\n")
            with mock.patch.object(port_classfile.shutil, "which", return_value=None):
                with mock.patch.dict(os.environ, {"JAVA_HOME": ""}, clear=False):
                    resolved = port_classfile._resolve_jdk_tool("javac", repo_root=root)
            self.assertEqual(Path(resolved), fake_javac)


    def test_explicit_java_home_selects_both_tools_over_an_older_path_jdk(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            (home / "bin").mkdir()
            (home / "release").write_text('JAVA_VERSION="25.0.5.1"\n')
            with mock.patch.dict(os.environ, {"JAVA_HOME": tmp}), \
                 mock.patch.object(port_classfile.shutil, "which", return_value="/usr/bin/java"):
                for name in ("javac", "java"):
                    tool = home / "bin" / (name + (".exe" if os.name == "nt" else ""))
                    tool.touch()
                    self.assertEqual(Path(port_classfile._resolve_jdk_tool(name)), tool)

    def test_resolve_jdk_tool_caches_default_lookup_by_env(self):
        port_classfile._resolve_jdk_tool.cache_clear()
        with mock.patch.dict(os.environ, {"PATH": "/fake/bin", "JAVA_HOME": ""}, clear=False), \
             mock.patch.object(port_classfile.shutil, "which", return_value="/fake/bin/java") as which_mock:
            self.assertEqual(port_classfile._resolve_jdk_tool("java"), "java")
            self.assertEqual(port_classfile._resolve_jdk_tool("java"), "java")
            self.assertEqual(which_mock.call_count, 1)

    def test_reader_command_uses_tiered_stop_level_1_by_default(self):
        with mock.patch.object(port_classfile, "_resolve_jdk_tool", return_value="/jdk/bin/java"), \
             mock.patch.object(port_classfile, "_compiled_reader", return_value="/tmp/reader"):
            with mock.patch.dict(os.environ, {"MMC_PORT_READER_FULL_JIT": ""}, clear=False):
                cmd = port_classfile._reader_command("SampleReader", b"class SampleReader {}")
                self.assertIn("-XX:TieredStopAtLevel=1", cmd)
            with mock.patch.dict(os.environ, {"MMC_PORT_READER_FULL_JIT": "1"}, clear=False):
                cmd = port_classfile._reader_command("SampleReader", b"class SampleReader {}")
                self.assertNotIn("-XX:TieredStopAtLevel=1", cmd)

    def test_require_jdk_caches_skip_reason(self):
        import port_test_fixture
        port_test_fixture.require_jdk.cache_clear()
        try:
            with mock.patch.object(port_test_fixture.shutil, "which", return_value=None) as which_mock:
                with self.assertRaises(unittest.SkipTest):
                    port_test_fixture.require_jdk()
                with self.assertRaises(unittest.SkipTest):
                    port_test_fixture.require_jdk()
                self.assertEqual(which_mock.call_count, 1)
        finally:
            port_test_fixture.require_jdk.cache_clear()

if __name__ == "__main__":
    unittest.main()
