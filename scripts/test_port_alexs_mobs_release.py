"""The released art stays in the mod archive, including its unnamespaced JPEG."""

import importlib.util
import io
from pathlib import Path
import unittest
from zipfile import ZipFile

import port_jar


def stage(original):
    spec = importlib.util.spec_from_file_location(
        "alexs_mobs_assets", Path(__file__).with_name("stage-alexs-mobs-assets.py"))
    assets = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(assets)
    src, dst = io.BytesIO(), io.BytesIO()
    with ZipFile(src, "w") as archive:
        for path, content in original.items():
            archive.writestr(path, content)
    with ZipFile(src) as source, ZipFile(dst, "w") as output:
        assets.stage_release_assets(source, output)
    with ZipFile(dst) as result:
        return {name: result.read(name) for name in result.namelist()}


class ReleaseMedia(unittest.TestCase):
    def test_only_known_root_image_gets_the_resource_namespace(self):
        source = {"assets/pepe.jpg": b"image", "assets/other.jpg": b"unrelated"}
        self.assertEqual(stage(source), {"assets/alexsmobs/pepe.jpg": b"image"})

    def test_image_cannot_shadow_a_namespaced_file(self):
        with self.assertRaisesRegex(ValueError, "Duplicate staged asset"):
            stage({"assets/pepe.jpg": b"new", "assets/alexsmobs/pepe.jpg": b"old"})

    def test_unrecognized_locale_remains_unmodified(self):
        path = "assets/alexsmobs/lang/sv_se.json"
        data = b'{"a":"joined"\r\n  "b":"lines"}'
        self.assertEqual(port_jar.language_bytes(data, path), data)
        with self.assertRaises(ValueError):
            port_jar.lang(data, path)
        self.assertEqual(stage({path: b'{"a":"b"}'}), {path: b'{"a":"b"}'})
