"""Synthetic release assets and a mocked REST API; never publish a release."""
import copy
import gzip
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import release_candidate as candidate


REPO = "devmogged/moddedMC-rust"
TAG = "v0.2.0"
COMMIT = "a" * 40
RELEASE_ID = 12


def draft(tag=TAG, release_id=RELEASE_ID):
    return {"id": release_id, "tag_name": tag, "draft": True, "prerelease": "-" in tag}


class CandidateTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.out = root / "out"
        self.out.mkdir()
        self.paths = {}
        base = f"https://github.com/{REPO}/releases/download/{TAG}"
        entries = []
        for role in ("server", "agent"):
            name = f"moddedmc-{role}-windows-x86_64.exe"
            raw = (role + " test executable").encode()
            self.write(name, raw, self.out)
            compressed = gzip.compress(raw)
            self.write(f"{name}.gz", compressed, self.out)
            entries.append({"role": role, "target": "windows-x86_64", "url": f"{base}/{name}",
                            "sha256": hashlib.sha256(raw).hexdigest(), "size": len(raw),
                            "gz_url": f"{base}/{name}.gz", "gz_size": len(compressed)})
        self.manifest = {"version": TAG, "files": entries}
        self.write_manifest()
        self.companion = self.out / "moddedmc-companion.jar"
        self.companion_source = root / "fabric.mod.json"
        self.companion_properties = root / "gradle.properties"
        self.companion_source.write_text(json.dumps({"id": "moddedmc-companion", "version": "${version}",
                                              "environment": "client", "depends": {
                                                  "minecraft": "26.3", "java": ">=25",
                                                  "fabricloader": ">=0.20.1"}}), encoding="utf-8")
        self.companion_properties.write_text("version=0.1.0\n", encoding="utf-8")
        self.expected_companion = candidate.companion_metadata(self.companion_source, self.companion_properties)
        self.write_companion("moddedmc-companion")
        self.setup = f"moddedMC_{TAG[1:]}_x64-setup.exe"
        self.write(self.setup, b"test installer", root)
        self.write(f"{self.setup}.sig", b"test signature", root)
        self.artifacts = [str(self.paths[name]) for name in (self.setup, f"{self.setup}.sig")]
        self.latest = root / "latest.json"
        self.paths[self.latest.name] = self.latest
        self.updater = {"version": TAG[1:], "platforms": {
            name: {"signature": "test signature",
                   "url": f"https://api.github.com/repos/{REPO}/releases/assets/{list(self.paths).index(self.setup)+1}"}
            for name in ("windows-x86_64", "windows-x86_64-nsis")}}
        self.write_updater()

    def write(self, name, data, root):
        path = root / name
        path.write_bytes(data)
        self.paths[name] = path

    def write_manifest(self):
        self.write("runtime.json", json.dumps(self.manifest).encode(), self.out)

    def write_updater(self):
        self.latest.write_text(json.dumps(self.updater), encoding="utf-8")

    def write_companion(self, mod_id, **changes):
        with zipfile.ZipFile(self.companion, "w") as jar:
            jar.writestr("fabric.mod.json", json.dumps({**self.expected_companion, "id": mod_id, **changes}))
        self.paths[self.companion.name] = self.companion

    def assets(self):
        return [{"id": i, "name": name, "state": "uploaded", "size": path.stat().st_size,
                 "digest": "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()}
                for i, (name, path) in enumerate(self.paths.items(), 1)]

    def verify(self, assets=None):
        return candidate.verify_assets(self.assets() if assets is None else assets, self.artifacts,
                                       self.latest, self.out, REPO, TAG, self.expected_companion)

    def test_complete_candidate(self):
        self.assertEqual(set(self.verify()), set(self.paths))

    def test_missing_extra_duplicate_remote_asset(self):
        assets = self.assets()
        for variant in (assets[:-1], assets + [{**assets[-1], "name": "stale.exe", "id": 123}],
                        assets + [assets[-1]]):
            with self.subTest(variant=variant[-1]["name"]), self.assertRaises(ValueError):
                self.verify(variant)

    def test_incomplete_unknown_digest_and_remote_bytes(self):
        for changes in ({"state": "starter"}, {"digest": None}, {"size": 0},
                        {"digest": "sha256:" + "0" * 64}, {"size": 999}):
            assets = self.assets()
            assets[0].update(changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.verify(assets)

    def test_invalid_runtime_manifest(self):
        for key, value in (("url", "https://example.invalid/server.exe"), ("sha256", "0" * 64),
                           ("size", 999), ("gz_size", 999), ("target", "linux")):
            previous = self.manifest["files"][0][key]
            self.manifest["files"][0][key] = value
            self.write_manifest()
            with self.subTest(field=key), self.assertRaises(ValueError):
                self.verify()
            self.manifest["files"][0][key] = previous

    def test_gzip_must_reproduce_runtime_bytes(self):
        name = "moddedmc-server-windows-x86_64.exe.gz"
        compressed = gzip.compress(b"wrong")
        self.write(name, compressed, self.out)
        self.manifest["files"][0]["gz_size"] = len(compressed)
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "does not reproduce"):
            self.verify()

    def test_wrong_companion(self):
        self.write_companion("not-the-companion")
        with self.assertRaisesRegex(ValueError, "Not the production"):
            self.verify()

    def test_companion_version_dependency_match(self):
        self.write_companion("moddedmc-companion", version="0.0.1")
        with self.assertRaisesRegex(ValueError, "differs from the tagged source"):
            self.verify()
        self.write_companion("moddedmc-companion", depends={"minecraft": "26.4.1"})
        with self.assertRaisesRegex(ValueError, "differs from the tagged source"):
            self.verify()
        self.write_companion("moddedmc-companion", jars=[{"file": "META-INF/jars/fixture.jar"}])
        self.assertIn(self.companion.name, self.verify())

    def test_unexpected_local_asset(self):
        (self.out / "stale.exe").write_bytes(b"old")
        with self.assertRaisesRegex(ValueError, "Unexpected"):
            self.verify()

    def test_updater_signature_url_and_version(self):
        primary = self.updater["platforms"]["windows-x86_64"]
        for key, value in (("signature", "different"), ("url", "https://example.invalid/setup.exe")):
            previous = primary[key]
            primary[key] = value
            self.write_updater()
            with self.subTest(field=key), self.assertRaisesRegex(ValueError, "signed installer"):
                self.verify()
            primary[key] = previous
        self.updater["version"] = "0.1.0"
        self.write_updater()
        with self.assertRaisesRegex(ValueError, "version differs"):
            self.verify()

    def test_updater_rejects_stale_platform(self):
        self.updater["platforms"]["linux-x86_64"] = self.updater["platforms"]["windows-x86_64"]
        self.write_updater()
        with self.assertRaisesRegex(ValueError, "advertise only"):
            self.verify()

    def test_optional_runtime_delta(self):
        name = "moddedmc-agent-windows-x86_64.exe." + "b" * 12 + ".zst"
        raw = b"test patch"
        self.write(name, raw, self.out)
        self.manifest["files"][1]["patches"] = [{"from_sha256": "b" * 64, "size": len(raw),
                                                "url": f"https://github.com/{REPO}/releases/download/{TAG}/{name}"}]
        self.write_manifest()
        self.assertIn(name, self.verify())
        self.manifest["files"][1]["patches"][0]["size"] += 1
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "Wrong patch size"):
            self.verify()

    def test_draft_selection_never_uses_published_release(self):
        self.assertIsNone(candidate.selected_draft([], TAG))
        self.assertEqual(candidate.selected_draft([draft()], TAG, RELEASE_ID), RELEASE_ID)
        for releases, wanted in (([{**draft(), "draft": False}], None), ([draft(), draft()], None),
                                 ([draft(release_id=99)], RELEASE_ID), ([], RELEASE_ID),
                                 ([{**draft(), "prerelease": True}], None)):
            with self.subTest(releases=releases), self.assertRaises(ValueError):
                candidate.selected_draft(releases, TAG, wanted)

    @patch.object(candidate, "api")
    def test_tag_is_checked_after_annotated_tag_resolution(self, api):
        api.side_effect = [{"object": {"type": "tag", "sha": "b" * 40}},
                           {"object": {"type": "commit", "sha": COMMIT}}]
        candidate.verify_remote_tag(REPO, TAG, COMMIT)
        api.side_effect = [{"object": {"type": "commit", "sha": "c" * 40}}]
        with self.assertRaisesRegex(ValueError, "tag moved"):
            candidate.verify_remote_tag(REPO, TAG, COMMIT)

    @patch.object(candidate, "api")
    def test_verify_then_promote_only_exact_draft(self, api):
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft()], self.assets()]
        receipt = candidate.verify_candidate(REPO, TAG, COMMIT, RELEASE_ID,
                                             self.artifacts, self.latest, self.out, self.expected_companion)
        published = {**draft(), "draft": False}
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft()], self.assets(), published]
        candidate.promote_candidate(REPO, TAG, COMMIT, RELEASE_ID, receipt)
        self.assertEqual(api.call_args.args, (f"repos/{REPO}/releases/{RELEASE_ID}", "--method", "PATCH",
                                             "-F", "draft=false", "-F", "prerelease=false",
                                             "-f", "make_latest=true"))

    @patch.object(candidate, "api")
    def test_candidate_cannot_publish_after_change_or_wrong_receipt(self, api):
        receipt = {"repo": REPO, "tag": TAG, "commit": COMMIT, "id": RELEASE_ID, "assets": self.verify()}
        for change in ({"id": 99}, {"tag": "v1.0.0"}, {"commit": "b" * 40}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                candidate.promote_candidate(REPO, TAG, COMMIT, RELEASE_ID, {**receipt, **change})
            api.assert_not_called()
        changed = copy.deepcopy(self.assets())
        changed[0]["id"] = 123
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft()], changed]
        with self.assertRaisesRegex(ValueError, "changed after verification"):
            candidate.promote_candidate(REPO, TAG, COMMIT, RELEASE_ID, receipt)
        self.assertEqual(api.call_count, 3)

    @patch.object(candidate, "api")
    def test_prerelease_never_becomes_latest(self, api):
        tag = "v0.2.0-rc.1"
        receipt = {"repo": REPO, "tag": tag, "commit": COMMIT, "id": RELEASE_ID, "assets": self.verify()}
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft(tag)], self.assets(),
                           {**draft(tag), "draft": False}]
        candidate.promote_candidate(REPO, tag, COMMIT, RELEASE_ID, receipt)
        self.assertEqual(api.call_args.args[-1], "make_latest=false")


if __name__ == "__main__":
    unittest.main()
