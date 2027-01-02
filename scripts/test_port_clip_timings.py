"""The reviewed resource path and clip select the duration; no class or client is executed."""

import contextlib
import hashlib
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_clip_timings as clips
import port_jar


LEGACY = "assets/sample/animations/entity/owl.animation.json"
MODERN = LEGACY.replace("/animations/", "/geckolib/animations/")


def document(value='{"animation_length":1.25}'):
    return '{"format_version":"1.8.0","animations":{"eat":' + value + '}}'


class ClipTimings(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.jar = self.root / "release.jar"

    def fixture(self, files):
        with zipfile.ZipFile(self.jar, "w") as archive:
            for path, raw in files.items():
                archive.writestr(path, raw)
        return dict(sha256=hashlib.sha256(self.jar.read_bytes()).hexdigest(), namespace="sample",
                    clips={"owl": ["entity/owl", "eat"]})

    def test_duplicate_animation_names_only_outside_the_selection(self):
        raw = document().replace('"eat":', '"idle":{}, "idle":{"loop":true}, "eat":')
        self.assertEqual(clips.read(self.jar, self.fixture({LEGACY: raw})), {"owl": 25})
        profile = self.fixture({LEGACY: raw})
        profile["clips"]["idle"] = ["entity/owl", "idle"]
        with self.assertRaisesRegex(ValueError, "duplicate key"):
            clips.read(self.jar, profile)

    def test_repeated_selected_clip_fields_and_root_keys_are_rejected(self):
        for raw in (document().replace('"eat":', '"eat":{}, "eat":'),
                    document().replace('"animations":', '"animations":{}, "animations":'),
                    document('{"animation_length":1, "bones":{"wing":{}, "wing":{}}}'),
                    document('{"animation_length":1, "timeline":[{"hit":0, "hit":1}]}')):
            with self.subTest(raw=raw), self.assertRaisesRegex(ValueError, "duplicate key"):
                clips.read(self.jar, self.fixture({LEGACY: raw}))

    def test_legacy_and_geckolib_exact_resource_distinct_from_juvenile(self):
        for path in (LEGACY, MODERN):
            with self.subTest(path=path):
                profile = self.fixture({path: document('{"animation_length":1.6667,"loop":false}'),
                                        path.replace("owl.", "baby_owl."): document()})
                self.assertEqual(clips.read(self.jar, profile), {"owl": 34})

    def test_selected_warm_visit_reuses_verified_metadata_not_other_assets(self):
        profile = self.fixture({
            LEGACY: document(),
            LEGACY.replace("owl.", "baby_owl."): document('{"animation_length":5}'),
            "assets/sample/models/unused.json": '{"authored_marker":1}',
        })
        with port_jar.reuse_release_metadata():
            port_jar.Release(self.jar, normalize=False)
            original = zipfile.ZipFile.read
            visited = []

            def record(archive, name, *args, **kwargs):
                visited.append(name.filename if isinstance(name, zipfile.ZipInfo) else name)
                return original(archive, name, *args, **kwargs)

            with patch.object(zipfile.ZipFile, "read", record):
                self.assertEqual(clips.read(self.jar, profile), {"owl": 25})
            self.assertEqual(visited, [LEGACY])

    def test_fractional_final_tick_never_disappears(self):
        for length, count in [("2", 40), ("1.125", 23), ("1.7083", 35), ("1.250000000000000001", 26)]:
            with self.subTest(length=length):
                profile = self.fixture({LEGACY: document('{"animation_length":' + length + '}')})
                self.assertEqual(clips.read(self.jar, profile)["owl"], count)

    def test_multiple_clips_and_deterministic_render(self):
        raw = document().replace('"eat":', '"rest":{"animation_length":2},"eat":')
        profile = self.fixture({LEGACY: raw})
        profile["clips"]["finch"] = ["entity/owl", "rest"]
        ticks = clips.read(self.jar, profile)
        self.assertEqual(ticks, {"finch": 40, "owl": 25})
        output = clips.render(ticks, profile["sha256"])
        self.assertLess(output.index('"finch" => Some(40)'), output.index('"owl" => Some(25)'))
        self.assertNotIn("animation_length", output)

    def test_release_digest_and_resource_identity_are_required(self):
        profile = self.fixture({LEGACY: document()})
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            clips.read(self.jar, {**profile, "sha256": "a" * 64})
        for resource, clip in (("entity/missing", "eat"), ("entity/owl", "Eat"),
                               ("../entity/owl", "eat"), ("/entity/owl", "eat")):
            with self.subTest(resource=resource, clip=clip), self.assertRaises(ValueError):
                clips.read(self.jar, {**profile, "clips": {"owl": [resource, clip]}})
        for invalid in ({"extra": True}, {"namespace": "sample/"}, {"clips": {}},
                        {"clips": {'"': ["entity/owl", "eat"]}}, {"clips": {"owl": "entity/owl"}}):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                clips.read(self.jar, {**profile, **invalid})

    def test_identical_path_aliases_are_ambiguous(self):
        profile = self.fixture({LEGACY: document(), MODERN: document()})
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            clips.read(self.jar, profile)

    def test_duplicate_json_invalid_number_and_unknown_time_overrides_are_not_guessed(self):
        for value in ("null", "{}", '{"animation_length":2,"animation_length":3}',
                      '{"animation_length":2,"loop":true}', '{"animation_length":2,"loop":0}',
                      '{"animation_length":2,"loop":"hold_on_last_frame"}',
                      '{"animation_length":2,"anim_time_update":"query.life_time"}',
                      '{"animation_length":2,"start_delay":4}',
                      *('{"animation_length":' + n + '}' for n in
                        ("false", "0", "-1", '"1.5"', "NaN", "Infinity", "1e99", "1e-100"))):
            with self.subTest(value=value), self.assertRaises(ValueError):
                clips.read(self.jar, self.fixture({LEGACY: document(value)}))
        with self.assertRaisesRegex(ValueError, "unsupported"):
            clips.read(self.jar, self.fixture({MODERN: document().replace("1.8.0", "2.0.0")}))

    def test_check_fails_on_drift_without_overwriting_the_consumer(self):
        profile = self.fixture({LEGACY: document()})
        fixture, output = self.root / "clips.toml", self.root / "timings.rs"
        fixture.write_text(f'sha256 = "{profile["sha256"]}"\nnamespace = "sample"\n'
                           '[clips]\nowl = ["entity/owl", "eat"]\n', encoding="utf-8")
        with patch.object(sys, "argv", ["clips", str(self.jar), str(fixture), "--check", str(output)]):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as result:
                output.write_text("drift", encoding="utf-8")
                clips.main()
            self.assertEqual(result.exception.code, 2)
            self.assertEqual(output.read_text(encoding="utf-8"), "drift")
            output.write_text(clips.render({"owl": 25}, profile["sha256"]), encoding="utf-8", newline="\r\n")
            with contextlib.redirect_stdout(io.StringIO()) as log:
                clips.main()
            self.assertTrue(json.loads(log.getvalue())["checked"])


if __name__ == "__main__":
    unittest.main()
