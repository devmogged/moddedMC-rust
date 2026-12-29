"""Synthetic release assets and a mocked REST API; never publish a release."""
import copy
import gzip
import hashlib
import json
import shutil
import subprocess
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
RUN_ID = "42"


def draft(tag=TAG, release_id=RELEASE_ID):
    return {"id": release_id, "tag_name": tag, "draft": True, "prerelease": "-" in tag,
            "body": candidate.RELEASE_BODY + "\n\n" + candidate.owner_marker(COMMIT, RUN_ID)}


class CandidateTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.out = root / "out"
        self.out.mkdir()
        self.previous = root / "previous-runtime"
        self.previous.mkdir()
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
                                       self.latest, self.out, REPO, TAG, self.expected_companion, self.previous)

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

    def test_runtime_manifest_body_limit_matches_installed_app(self):
        raw = json.dumps(self.manifest).encode("utf-8")
        padded = raw + b" " * (candidate.MAX_RUNTIME_MANIFEST - len(raw))
        self.assertEqual(len(padded), 64 * 1024)
        self.write("runtime.json", padded, self.out)
        self.assertEqual(set(self.verify()), set(self.paths))
        # Remote metadata is freshly rehashed, so this is an app-body
        # compatibility refusal rather than a stale-asset hash refusal.
        self.write("runtime.json", padded + b" ", self.out)
        with self.assertRaisesRegex(ValueError, "Runtime manifest exceeds app body limit"):
            self.verify()

    def test_runtime_manifest_duplicate_or_nonfinite_json_cannot_be_verified(self):
        raw = json.dumps(self.manifest)
        for ambiguous in [
            '{"version": "v0.0.0", ' + raw[1:],
            '{"files": [], ' + raw[1:],
            raw.replace('"size":', '"size": 0, "size":', 1),
        ]:
            with self.subTest(ambiguous=ambiguous):
                self.write("runtime.json", ambiguous.encode("utf-8"), self.out)
                with self.assertRaisesRegex(ValueError, "Duplicate runtime manifest field"):
                    self.verify()
        for token in ("NaN", "Infinity", "-Infinity"):
            with self.subTest(token=token):
                self.write("runtime.json", ('{"ignored": ' + token + ', ' + raw[1:]).encode("utf-8"),
                           self.out)
                with self.assertRaisesRegex(ValueError, "Invalid runtime manifest number"):
                    self.verify()
        self.write_manifest()
        self.assertEqual(set(self.verify()), set(self.paths))

    def test_runtime_sizes_must_be_exact_unsigned_integers(self):
        self.assertTrue(candidate.runtime_size_matches(0, 0))
        self.assertTrue(candidate.runtime_size_matches(2**64 - 1, 2**64 - 1))
        self.assertFalse(candidate.runtime_size_matches(2**64, 2**64))
        self.assertFalse(candidate.runtime_size_matches(-1, -1))
        self.assertFalse(candidate.runtime_size_matches(True, 1))
        self.assertFalse(candidate.runtime_size_matches(1.0, 1))
        for key, message in [("size", "Runtime mismatch"), ("gz_size", "Compressed size mismatch")]:
            previous = self.manifest["files"][0][key]
            for value in (float(previous), True, -1, 2**64, None, str(previous)):
                with self.subTest(field=key, value=value):
                    self.manifest["files"][0][key] = value
                    self.write_manifest()
                    with self.assertRaisesRegex(ValueError, message):
                        self.verify()
            self.manifest["files"][0][key] = previous
        self.write_manifest()
        self.assertEqual(set(self.verify()), set(self.paths))

    def test_runtime_patch_size_is_typed_before_delta_reconstruction(self):
        exe = "moddedmc-agent-windows-x86_64.exe"
        old_hash = hashlib.sha256(b"synthetic old executable").hexdigest()
        name = f"{exe}.{old_hash[:12]}.zst"
        # Intentionally inert bytes: malformed typed metadata must fail
        # before even invoking the existing verified-delta routine.
        self.write(name, b"unexecuted test wrapper", self.out)
        size = self.paths[name].stat().st_size
        for value in (float(size), True, -1, 2**64, None, str(size)):
            with self.subTest(value=value):
                self.manifest["files"][1]["patches"] = [
                    {"from_sha256": old_hash, "size": value,
                     "url": f"https://github.com/{REPO}/releases/download/{TAG}/{name}"}
                ]
                self.write_manifest()
                with patch.object(candidate, "verify_delta",
                                  side_effect=AssertionError("invalid size reached delta decoding")):
                    with self.assertRaisesRegex(ValueError, "Wrong patch size"):
                        self.verify()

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

    @unittest.skipUnless(shutil.which("zstd"), "zstd executable unavailable for delta fixture")
    def test_optional_runtime_delta(self):
        exe = "moddedmc-agent-windows-x86_64.exe"
        old = self.previous / exe
        old.write_bytes(b"old agent")
        old_hash = hashlib.sha256(old.read_bytes()).hexdigest()
        name = f"{exe}.{old_hash[:12]}.zst"
        path = self.out / name
        subprocess.run(["zstd", f"--patch-from={old}", str(self.out / exe), "-o", str(path)],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.paths[name] = path
        size = path.stat().st_size
        self.manifest["files"][1]["patches"] = [{"from_sha256": old_hash, "size": size,
                                                "url": f"https://github.com/{REPO}/releases/download/{TAG}/{name}"}]
        self.write_manifest()
        self.assertIn(name, self.verify())
        self.manifest["files"][1]["patches"][0]["size"] += 1
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "Wrong patch size"):
            self.verify()
        self.manifest["files"][1]["patches"][0]["size"] = size
        self.write_manifest()
        old.write_bytes(b"incorrect old agent")
        with self.assertRaisesRegex(ValueError, "Previous executable digest differs"):
            self.verify()

    def test_draft_selection_never_uses_published_or_unowned_release(self):
        self.assertIsNone(candidate.selected_draft([], TAG, COMMIT, RUN_ID))
        self.assertEqual(candidate.selected_draft([draft()], TAG, COMMIT, RUN_ID, RELEASE_ID), RELEASE_ID)
        for releases, wanted in (([{**draft(), "draft": False}], None), ([draft(), draft()], None),
                                 ([draft(release_id=99)], RELEASE_ID), ([], RELEASE_ID),
                                 ([{**draft(), "prerelease": True}], None),
                                 ([{**draft(), "body": "manual draft"}], None),
                                 ([{**draft(), "body": candidate.owner_marker(COMMIT, "99")}], RELEASE_ID)):
            with self.subTest(releases=releases), self.assertRaises(ValueError):
                candidate.selected_draft(releases, TAG, COMMIT, RUN_ID, wanted)

    @patch.object(candidate, "api")
    def test_prepare_owns_candidate_and_reuses_only_same_run(self, api):
        remote_tag = {"object": {"type": "commit", "sha": COMMIT}}
        api.side_effect = [remote_tag, [], draft(), remote_tag, [draft()]]
        self.assertEqual(candidate.prepare_candidate(REPO, TAG, COMMIT, RUN_ID), RELEASE_ID)
        args = api.call_args_list[2].args
        self.assertEqual(args[:3], (f"repos/{REPO}/releases", "--method", "POST"))
        self.assertIn("draft=true", args)
        self.assertIn(candidate.owner_marker(COMMIT, RUN_ID), args[10])
        api.reset_mock()
        api.side_effect = [remote_tag, [draft()], remote_tag, [draft()]]
        self.assertEqual(candidate.prepare_candidate(REPO, TAG, COMMIT, RUN_ID), RELEASE_ID)
        self.assertFalse(any("POST" in call.args for call in api.call_args_list))
        api.reset_mock()
        api.side_effect = [remote_tag, [{**draft(), "body": "unowned"}]]
        with self.assertRaisesRegex(ValueError, "not owned"):
            candidate.prepare_candidate(REPO, TAG, COMMIT, RUN_ID)
        self.assertFalse(any("POST" in call.args for call in api.call_args_list))

    @patch.object(candidate, "upload_asset")
    @patch.object(candidate, "list_assets")
    @patch.object(candidate, "guard")
    @patch.object(candidate, "api")
    def test_stage_runtime_replaces_only_named_asset_by_owned_id(self, api, guard, list_assets, upload):
        assets = self.assets()
        changed = next(asset for asset in assets if asset["name"] == "runtime.json")
        changed["digest"] = "sha256:" + "0" * 64
        list_assets.return_value = assets
        candidate.stage_runtime(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID, self.out,
                                self.expected_companion, self.previous)
        api.assert_called_once_with(f"repos/{REPO}/releases/assets/{changed['id']}", "--method", "DELETE")
        upload.assert_called_once()
        self.assertEqual(upload.call_args.args[:3], (REPO, RELEASE_ID, self.out / "runtime.json"))
        self.assertTrue(all(call.args == (REPO, TAG, COMMIT, RUN_ID, RELEASE_ID)
                            for call in guard.call_args_list))
        guard.side_effect = ValueError("not owned")
        upload.reset_mock()
        api.reset_mock()
        with self.assertRaisesRegex(ValueError, "not owned"):
            candidate.stage_runtime(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID, self.out,
                                    self.expected_companion, self.previous)
        upload.assert_not_called()
        api.assert_not_called()

    @patch.dict("os.environ", {"GH_TOKEN": "synthetic-fixture-token"})
    @patch.object(candidate.http.client, "HTTPSConnection")
    def test_upload_targets_exact_id_without_following_redirects(self, connection):
        path = self.out / "runtime.json"
        size, digest = candidate.file_digest(path)
        response = connection.return_value.getresponse.return_value
        response.status = 201
        response.read.return_value = json.dumps({"id": 19, "name": path.name, "state": "uploaded",
                                                 "size": size, "digest": f"sha256:{digest}"}).encode()
        candidate.upload_asset(REPO, RELEASE_ID, path, size, digest)
        connection.assert_called_once_with("uploads.github.com", timeout=300)
        args = connection.return_value.request.call_args
        self.assertEqual(args.args, ("POST", f"/repos/{REPO}/releases/{RELEASE_ID}/assets?name=runtime.json"))
        self.assertEqual(args.kwargs["headers"]["Content-Length"], str(size))
        connection.return_value.close.assert_called_once()
        response.status = 302
        with self.assertRaisesRegex(ValueError, "HTTP 302"):
            candidate.upload_asset(REPO, RELEASE_ID, path, size, digest)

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
        receipt = candidate.verify_candidate(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID,
                                             self.artifacts, self.latest, self.out, self.expected_companion, self.previous)
        published = {**draft(), "draft": False}
        api.reset_mock()
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft()], self.assets(), published,
                           {"object": {"type": "commit", "sha": COMMIT}}, published, self.assets()]
        candidate.promote_candidate(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID, receipt)
        self.assertEqual(api.call_args_list[3].args, (f"repos/{REPO}/releases/{RELEASE_ID}", "--method", "PATCH",
                                             "-F", "draft=false", "-F", "prerelease=false",
                                             "-f", "make_latest=true"))

    @patch.object(candidate, "api")
    def test_candidate_cannot_publish_after_change_or_wrong_receipt(self, api):
        receipt = {"repo": REPO, "tag": TAG, "commit": COMMIT, "run_id": RUN_ID, "id": RELEASE_ID, "assets": self.verify()}
        for change in ({"id": 99}, {"tag": "v1.0.0"}, {"commit": "b" * 40}, {"run_id": "99"}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                candidate.promote_candidate(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID, {**receipt, **change})
            api.assert_not_called()
        changed = copy.deepcopy(self.assets())
        changed[0]["id"] = 123
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft()], changed]
        with self.assertRaisesRegex(ValueError, "changed after verification"):
            candidate.promote_candidate(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID, receipt)
        self.assertEqual(api.call_count, 3)

    @patch.object(candidate, "api")
    def test_post_promotion_detects_external_drift_without_second_patch(self, api):
        receipt = {"repo": REPO, "tag": TAG, "commit": COMMIT, "run_id": RUN_ID,
                   "id": RELEASE_ID, "assets": self.verify()}
        changed = copy.deepcopy(self.assets())
        changed[0]["id"] = 123
        tag = {"object": {"type": "commit", "sha": COMMIT}}
        published = {**draft(), "draft": False}
        api.side_effect = [tag, [draft()], self.assets(), published, tag, published, changed]
        with self.assertRaisesRegex(ValueError, "Published release changed externally"):
            candidate.promote_candidate(REPO, TAG, COMMIT, RUN_ID, RELEASE_ID, receipt)
        self.assertEqual(sum("PATCH" in call.args for call in api.call_args_list), 1)

    @patch.object(candidate, "api")
    def test_prerelease_never_becomes_latest(self, api):
        tag = "v0.2.0-rc.1"
        receipt = {"repo": REPO, "tag": tag, "commit": COMMIT, "run_id": RUN_ID, "id": RELEASE_ID, "assets": self.verify()}
        api.side_effect = [{"object": {"type": "commit", "sha": COMMIT}}, [draft(tag)], self.assets(),
                           {**draft(tag), "draft": False}, {"object": {"type": "commit", "sha": COMMIT}},
                           {**draft(tag), "draft": False}, self.assets()]
        candidate.promote_candidate(REPO, tag, COMMIT, RUN_ID, RELEASE_ID, receipt)
        self.assertEqual(api.call_args_list[3].args[-1], "make_latest=false")


if __name__ == "__main__":
    unittest.main()
