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

    def tearDown(self):
        port_classfile._compiled_reader.cache_clear()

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


if __name__ == "__main__":
    unittest.main()
