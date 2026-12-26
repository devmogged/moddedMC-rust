"""Offline mechanic evidence from synthetic releases. Never load the fixture classes."""

import json
from types import SimpleNamespace
from unittest.mock import patch
import zipfile

import port_hooks
import port_slice
from port_jar import Release
from port_test_fixture import JavaFixture


class SliceTest(JavaFixture):
    def release(self, source):
        self.compile_fixture({"demo/Test": source})
        self.jar = self.root / "release.jar"
        with zipfile.ZipFile(self.jar, "w") as archive:
            for path in sorted(self.root.rglob("*.class")):
                archive.write(path, path.relative_to(self.root).as_posix())

    def inspect(self, method="tick", *, callers=False, limit=5, offset=0):
        args = SimpleNamespace(owner="Test", method=method, callers=callers, limit=limit, offset=offset)
        return port_slice.evidence(self.root, self.jar, {}, [], None, args)

    def test_callers_share_one_verified_archive_and_prioritize_other_state_writers(self):
        self.release("""
            class Test {
                static { if (System.nanoTime() != 0) throw new Error("never load this class"); }
                static int BASE = 10;
                int cooldown;
                void tick() { if (cooldown < BASE) cooldown++; }
                void reset() { cooldown = 0; }
                void update() { tick(); }
            }""")
        default, = port_hooks.scan([dict(port=str(self.root), jar=str(self.jar))], trace={0})
        self.assertNotIn("members", default)
        with patch.object(Release, "members", side_effect=AssertionError("duplicate release pass")), \
                patch.object(port_hooks, "scan", wraps=port_hooks.scan) as scan:
            data = self.inspect(callers=True, limit=1)
        scan.assert_called_once()
        self.assertEqual(data["sha256"], default["sha256"])
        self.assertNotIn("members", data)
        self.assertEqual(data["graph"]["callers"], ["demo/Test.update()V"])
        self.assertEqual(data["graph"]["field_writers"], [("demo/Test.cooldown:I", "demo/Test.reset()V")])
        self.assertEqual(data["graph"]["field_writer_count"], 3)
        self.assertNotIn("never load this class", json.dumps(data))
        with zipfile.ZipFile(self.jar, "a") as archive:
            archive.writestr("../outside", "ignored")
        with self.assertRaisesRegex(ValueError, "invalid release member path"):
            self.inspect(callers=True)

    def test_trace_does_not_authorize_changed_class_bytes(self):
        self.release("class Test { void tick() {} }")
        row, = port_hooks.scan([dict(port=str(self.root), jar=str(self.jar))], trace={0}, include_members=True)
        with zipfile.ZipFile(self.jar, "w") as archive:
            archive.writestr("demo/Test.class", b"changed")
        with patch.object(port_hooks, "scan", return_value=[row]), self.assertRaisesRegex(ValueError, "release changed"):
            self.inspect(callers=True)
