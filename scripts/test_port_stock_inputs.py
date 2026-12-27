"""Private stock input recovery on a tiny pinned fixture."""

from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import mmc_port
import port_stock_inputs as stock


class StockInputs(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.home, self.output = root / "source", root / "output"
        self.loom = self.home / stock.LOOM

        def write(name, data):
            path = self.loom / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            return name, len(data), hashlib.sha1(data).hexdigest()

        digest = hashlib.sha1(b"sound").hexdigest()
        obj = dict(hash=digest, size=5)
        index = json.dumps(dict(objects={"a": obj, "alias": obj})).encode()
        self.enterContext(patch.object(stock, "INDEX", write(stock.INDEX[0], index)))
        self.enterContext(patch.object(stock, "CLIENT", write(stock.CLIENT[0], b"client")))
        self.obj = self.loom / write(f"assets/objects/{digest[:2]}/{digest}", b"sound")[0]

    def test_stage_only_verified_files_and_refuse_replacement(self):
        (self.home / "gradle.properties").write_text("private")
        (self.loom / "unrelated").write_text("unrelated")
        stock.stage(self.home, self.output)
        self.assertEqual(stock.verify(self.output)["objects_verified"], 1)
        self.assertEqual(sum(p.is_file() for p in self.output.rglob("*")), 3)
        with self.assertRaises(ValueError):
            stock.stage(self.home, self.output)
        with self.assertRaises(ValueError):
            stock.stage(self.home, self.home / "nested")

    def test_missing_and_same_size_damage_do_not_publish(self):
        self.obj.unlink()
        (self.loom / stock.CLIENT[0]).write_bytes(b"broken")
        report = stock.inspect(self.home)
        self.assertEqual((report["missing"], report["changed"]), (1, 1))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            stock.stage(self.home, self.output)
        self.assertFalse(self.output.exists())

    def test_staging_inside_a_checkout_requires_ignored_storage(self):
        subprocess.run(["git", "init", "-q", str(self.output.parent)], check=True)
        with self.assertRaisesRegex(ValueError, "ignored storage"):
            stock.stage(self.home, self.output)
        (self.output.parent / ".gitignore").write_text("/output/\n")
        with patch.object(stock, "inspect", wraps=stock.inspect) as inspect:
            with self.assertRaisesRegex(ValueError, "ignored storage"):
                stock.stage(self.home, self.output)
            inspect.assert_not_called()
        self.assertFalse(self.output.exists())
        self.output.mkdir()
        self.output = self.output / "private"
        stock.stage(self.home, self.output)
        self.assertEqual(stock.verify(self.output)["objects_verified"], 1)

    def test_wrong_index_is_never_parsed(self):
        (self.loom / stock.INDEX[0]).write_bytes(b"!" * stock.INDEX[1])
        report = stock.inspect(self.home)
        self.assertIsNone(report["objects_expected"])
        self.assertFalse(report["index_verified"])
        with self.assertRaisesRegex(ValueError, "incomplete"):
            stock.verify(self.home)

    def test_linked_object_rejected_even_if_contents_match(self):
        target = self.obj.rename(self.home / "outside")
        try:
            self.obj.symlink_to(target)
        except OSError as exc:
            self.skipTest(str(exc))
        with self.assertRaisesRegex(ValueError, "linked"):
            stock.stage(self.home, self.output)
        self.assertFalse(self.output.exists())

    def test_game_files_do_not_imply_a_provisioned_wrapper(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = mmc_port.main(["stock-inputs", "--gradle-home", str(self.home)])
        self.assertEqual(rc, 1)
        self.assertFalse(json.loads(out.getvalue())["wrapper_present"])
