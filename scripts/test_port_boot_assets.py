"""Fresh server pack placeholder warnings retain evidence, not resource files."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_boot_assets as assets
import port_checks


class BootAssets(unittest.TestCase):
    def setUp(self):
        self.world = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.cache = self.world / "cache/moddedmc"
        self.cache.mkdir(parents=True)
        self.marker = b'{"all":"moddedmc:block/placeholder","secret":"do not export"}'

    def pack(self, files):
        raw = io.BytesIO()
        with zipfile.ZipFile(raw, "w", zipfile.ZIP_DEFLATED) as bundle:
            for path, data in files.items():
                bundle.writestr(path, data)
        digest = hashlib.sha1(raw.getvalue()).hexdigest()
        (self.cache / f"resource-pack-{digest}.zip").write_bytes(raw.getvalue())
        return digest

    def receipts(self, *served):
        expected = {"demo": "a" * 64}
        lines = []
        for hashes in served:
            lines += ["[mods] SHA256 " + expected["demo"] + " demo.mmc",
                      "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc",
                      "11:22:34  " + assets.WARNING]
            for digest in hashes:
                lines.append(f"11:22:35  INFO moddedmc: serving resource pack on port 25769 (SHA-1 {digest})")
        log = self.world / "server.log"
        log.write_text("\n".join(lines))
        boots = port_checks.boot_receipts(log)
        assets.annotate(self.world, boots)
        with self.assertRaisesRegex(ValueError, "boot 1, line 3: WARN moddedmc: some content"):
            port_checks.audit_boot(boots, expected)
        return [boot["placeholder_refs"] for boot in boots]

    def test_opt_in_clean_served_gate_scans_without_warning_and_accepts_shared_snapshot(self):
        name = "assets/demo/models/block/pie.json"
        good = self.pack({name: b'{"textures":{"all":"demo:block/pie"}}'})
        bad = self.pack({name: self.marker})
        empty = self.pack({assets.BUILTIN: self.marker})
        malformed = self.pack({name: b'{"textures":'})
        escaped = self.pack({name: rb'{"all":"moddedmc:block\/placeholder"}'})
        expected = {"demo": "a" * 64}

        def verify(second, *, strict=True):
            boots = [dict(packages=expected, loaded=["demo"], diagnostics=[], served_sha1=digest,
                          served_line=1, pack_fetch=dict(sha1=digest, line=2),
                          process_exit=dict(line=3, code=0)) for digest in (good, second)]
            assets.annotate(self.world, boots, require_clean=strict)
            port_checks.audit_boot(boots, expected, require_process_exit=True,
                                   require_resource_pack_fetch=True, require_clean_served_pack=strict)
            return boots

        with patch.object(assets, "scan", wraps=assets.scan) as scan:
            boots = verify(good)
        scan.assert_called_once_with(self.world, good, strict=True)
        self.assertEqual([boot["placeholder_refs"]["matches"] for boot in boots], [0, 0])
        self.assertNotIn("placeholder_refs", verify(bad, strict=False)[1])
        for digest, message in ((bad, "contains placeholder references"), (escaped, "contains placeholder references"),
                                (malformed, "invalid or empty"), (empty, "invalid or empty"),
                                ("f" * 40, "invalid or empty")):
            with self.subTest(digest=digest), self.assertRaisesRegex(ValueError, f"boot 2: .*{message}"):
                verify(digest)

    def test_only_the_served_archive_is_scanned_once_and_output_is_bounded(self):
        self.pack({"assets/stale/model.json": self.marker})
        files = {f"assets/demo/models/block/pie_{i}.json": self.marker for i in range(15)}
        digest = self.pack({**files, assets.BUILTIN: self.marker, "assets/demo/art.png": self.marker,
                            "assets/demo/items/good.json": b'{"all":"demo:block/pie"}'})
        with patch.object(assets, "scan", wraps=assets.scan) as scan:
            first, second = self.receipts([digest], [digest])
        scan.assert_called_once_with(self.world, digest)
        self.assertEqual(first, second)
        self.assertEqual(first, dict(status="scanned", files=16, matches=15, examples=list(files)[:8]))
        self.assertNotIn("do not export", json.dumps(first))

    def test_missing_and_ambiguous_evidence_do_not_fall_back_to_the_only_cached_zip(self):
        digest = self.pack({"assets/demo/models/bad.json": self.marker})
        stale = "1" * 40
        first, second = self.receipts([], [digest, stale, digest])
        self.assertEqual(first, assets.unavailable("no served SHA-1 in log"))
        self.assertEqual(second, assets.unavailable("multiple served SHA-1s"))
        self.assertEqual(assets.scan(self.world, stale), assets.unavailable("served archive not present"))
        (self.cache / f"resource-pack-{digest}.zip").rename(self.cache / f"resource-pack-{stale}.zip")
        self.assertEqual(assets.scan(self.world, stale), assets.unavailable("served archive hash mismatch"))

    def test_invalid_or_large_members_are_not_reported_or_decompressed(self):
        digest = self.pack({"assets/demo/../private.json": self.marker})
        self.assertEqual(assets.scan(self.world, digest), assets.unavailable("invalid asset path"))
        normal = self.pack({"assets/demo/models/huge.json": b" " * 4096})
        with patch.object(zipfile.ZipFile, "read", side_effect=AssertionError):
            with patch.object(assets, "MAX_BYTES", 1024):
                self.assertEqual(assets.scan(self.world, normal), assets.unavailable("asset JSON exceeds limit"))
            with patch.object(assets.port_jar, "MAX_ENTRIES", 0):
                self.assertEqual(assets.scan(self.world, normal), assets.unavailable("archive entry limit"))
            with patch.object(assets, "MAX_BYTES", 10):
                self.assertEqual(assets.scan(self.world, normal), assets.unavailable("archive exceeds limit"))

    def test_zero_literal_matches_and_broken_archives_are_not_clean_boots(self):
        clean = self.pack({assets.BUILTIN: self.marker, "assets/demo/models/good.json": b"{}"})
        raw = b"not a zip"
        bad = hashlib.sha1(raw).hexdigest()
        (self.cache / f"resource-pack-{bad}.zip").write_bytes(raw)
        first, second = self.receipts([clean], [bad])
        self.assertEqual(first, dict(status="scanned", files=1, matches=0, examples=[]))
        self.assertEqual(second, assets.unavailable("unreadable served archive"))

    def test_optional_source_review_joins_example_paths_to_exact_missing_refs(self):
        jar = self.world / "pinned.jar"
        bad = "assets/demo/models/item/unlinked.json"
        good = "assets/demo/models/item/linked.json"
        malformed = "assets/demo/models/item/malformed.json"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr(bad, '{"textures":{"layer0":"demo:item/absent"}}')
            archive.writestr(good, '{"textures":{"layer0":"demo:item/present"}}')
            archive.writestr(malformed, '{"textures":"never include model payloads"}')
            archive.writestr("assets/demo/textures/item/present.png", b"never read art bytes")
        sha = hashlib.sha256(jar.read_bytes()).hexdigest()
        digest = self.pack({bad: self.marker, good: self.marker, malformed: self.marker})
        boot, = self.receipts([digest], [digest])[:1]
        real_read = zipfile.ZipFile.read

        def text_only(archive, name, *args, **kwargs):
            path = name.filename if isinstance(name, zipfile.ZipInfo) else name
            self.assertTrue(path.endswith(".json"), path)
            return real_read(archive, name, *args, **kwargs)

        with patch.object(zipfile.ZipFile, "read", text_only):
            result = assets.source_review(jar, sha, boot["examples"])
        self.assertEqual(result, dict(release_sha256=sha, review_only=True, models=[
            dict(path=bad, status="missing-source-reference", reference="assets/demo/textures/item/absent.png"),
            dict(path=good, status="source-references-present"),
            dict(path=malformed, status="unresolved"),
        ]))
        self.assertNotIn("pinned.jar", json.dumps(result))
        self.assertEqual(boot["matches"], 3)

    def test_source_review_refuses_unpinned_or_unbounded_input_before_resolving(self):
        jar = self.world / "not-pinned.jar"
        jar.write_bytes(b"archive bytes deliberately not parsed")
        model = "assets/demo/models/item/held.json"
        with patch("port_art.resolve") as resolve:
            for invalid in ("assets/demo/models/item/../held.json", "assets/demo/models/block/held.json",
                            "assets/demo/models/item/" + "x" * 256 + ".json", "/"+model):
                with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "safe assets/"):
                    assets.source_review(jar, "a"*64, [invalid])
            for models in ([], [model]*2, [model.replace("held", str(i)) for i in range(9)]):
                with self.assertRaisesRegex(ValueError, "distinct item model"):
                    assets.source_review(jar, "a"*64, models)
            with self.assertRaisesRegex(ValueError, "SHA-256 does not match"):
                assets.source_review(jar, "a"*64, [model])
            resolve.assert_not_called()

    def test_each_boot_uses_its_own_digest_even_after_the_diagnostic_excerpt_fills(self):
        first = self.pack({"assets/demo/models/a.json": self.marker})
        second = self.pack({"assets/demo/items/b.json": self.marker})
        reports = self.receipts([first], [second])
        self.assertEqual([r["examples"] for r in reports],
                         [["assets/demo/models/a.json"], ["assets/demo/items/b.json"]])
        log = self.world / "server.log"
        prefix = "11:22:31  WARN earlier warning\n" * 9
        log.write_text(log.read_text().replace("11:22:34", prefix + "11:22:34"))
        boots = port_checks.boot_receipts(log)
        assets.annotate(self.world, boots)
        self.assertEqual([b["placeholder_refs"] for b in boots], reports)
        self.assertEqual([b["unexpected"] for b in boots], [10, 10])

    def test_no_warning_does_not_scan_and_linked_caches_are_not_followed(self):
        digest = self.pack({"assets/demo/models/a.json": self.marker})
        with patch.object(assets, "scan", side_effect=AssertionError):
            assets.annotate(self.world, [{"served_sha1": digest}])
        linked = self.world / "other"
        linked.mkdir()
        try:
            (linked / "cache").symlink_to(self.world / "cache", target_is_directory=True)
        except OSError:
            self.skipTest("creating links is not supported on this platform")
        self.assertEqual(assets.scan(linked, digest), assets.unavailable("unreadable served archive"))

    def test_source_manifest_matches_explicit_namespaces_in_served_order(self):
        demo = "assets/demo/models/item/unlinked.json"
        other = "assets/other/models/item/linked.json"
        first, second = self.world / "signal-one.jar", self.world / "signal-two.jar"
        with zipfile.ZipFile(first, "w") as jar:
            jar.writestr(demo, '{"textures":{"layer0":"demo:item/absent"}}')
            jar.writestr(other, '{"textures":{"layer0":"other:item/wrong_provider"}}')
        with zipfile.ZipFile(second, "w") as jar:
            jar.writestr(other, '{"textures":{"layer0":"other:item/present"}}')
            jar.writestr("assets/other/textures/item/present.png", b"not read or copied")
        a, b = (hashlib.sha256(jar.read_bytes()).hexdigest() for jar in (first, second))
        path = self.world / "pins.json"
        pins = [{"namespace": "demo", "jar": first.name, "sha256": a},
                {"namespace": "other", "jar": second.name, "sha256": b}]
        path.write_text(json.dumps({"schema": 1, "releases": pins}))
        result = assets.manifest_review(path, [other, demo])
        self.assertEqual(result, dict(review_only=True, models=[
            dict(path=other, status="source-references-present", release_sha256=b),
            dict(path=demo, status="missing-source-reference", release_sha256=a,
                 reference="assets/demo/textures/item/absent.png")]))
        self.assertNotIn("signal-", json.dumps(result))

        pins[0]["sha256"] = b
        path.write_text(json.dumps({"schema": 1, "releases": pins}))
        with patch("port_art.resolve") as resolve:
            with self.assertRaisesRegex(ValueError, "SHA-256 does not match for demo"):
                assets.manifest_review(path, [demo])
            resolve.assert_not_called()

    def test_source_manifest_reports_cross_namespace_member_without_passing_missing_root(self):
        model = "assets/demo/models/block/root.json"
        ref = "assets/other/textures/block/shared.png"
        first, second = self.world / "private-root.jar", self.world / "private-dep.jar"
        with zipfile.ZipFile(first, "w") as jar:
            jar.writestr(model, '{"textures":{"all":"other:block/shared"}}')
        with zipfile.ZipFile(second, "w") as jar:
            jar.writestr(ref, b"do not read texture member")
        a, b = (hashlib.sha256(jar.read_bytes()).hexdigest() for jar in (first, second))
        path = self.world / "pins.json"
        pins = [{"namespace": "demo", "jar": first.name, "sha256": a},
                {"namespace": "other", "jar": second.name, "sha256": b}]
        original_read = zipfile.ZipFile.read

        def read_model_only(archive, member, *args, **kwargs):
            self.assertEqual(getattr(member, "filename", member), model)
            return original_read(archive, member, *args, **kwargs)

        def review():
            path.write_text(json.dumps({"schema": 1, "releases": pins}))
            with patch.object(zipfile.ZipFile, "read", read_model_only):
                return assets.manifest_review(path, [model])["models"][0]

        row = review()
        self.assertEqual(row["status"], "missing-source-reference")
        self.assertEqual(row["reference"], ref)
        self.assertEqual(row["dependency_source"], dict(status="member-listed", release_sha256=b))
        self.assertNotIn("private-", json.dumps(row))

        with zipfile.ZipFile(second, "w") as jar:
            jar.writestr("assets/other/textures/block/unrelated.png", b"do not read")
        self.assertEqual(review()["dependency_source"], dict(status="unverified-pin"))
        pins[1]["sha256"] = hashlib.sha256(second.read_bytes()).hexdigest()
        self.assertEqual(review()["dependency_source"]["status"], "member-not-listed")
        pins.pop()
        self.assertEqual(review()["dependency_source"], dict(status="no-pin"))

    def test_source_manifest_fails_closed_on_nonunique_or_missing_pins(self):
        path = self.world / "pins.json"
        model = "assets/demo/models/item/unlinked.json"
        pin = {"namespace": "other", "jar": "local.jar", "sha256": "a" * 64}
        with patch.object(assets, "source_review") as review:
            for releases, message in (([pin, pin], "duplicate release namespace"),
                                      ([pin], "no pinned release for model namespace")):
                path.write_text(json.dumps({"schema": 1, "releases": releases}))
                with self.assertRaisesRegex(ValueError, message):
                    assets.manifest_review(path, [model])
            path.write_text('{"schema":1,"schema":1,"releases":[]}')
            with self.assertRaisesRegex(ValueError, "duplicate key"):
                assets.manifest_review(path, [model])
            with patch.object(assets, "MAX_MANIFEST_BYTES", 12):
                with self.assertRaisesRegex(ValueError, "exceeds size limit"):
                    assets.manifest_review(path, [model])
            review.assert_not_called()

    def test_manifest_review_uses_exact_block_roots_without_an_item_wrapper(self):
        jar = self.world / "blocks.jar"
        block = "assets/demo/models/block/"
        valid, alias, parent, texture = [block + n + ".json" for n in ("valid", "alias", "parent", "texture")]
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr(valid, '{"textures":{"all":"demo:block/present"}}')
            archive.writestr("assets/demo/textures/block/present.png", b"not read")
            archive.writestr("assets/demo/models/item/alias.json", "{}")
            archive.writestr("assets/other/models/block/alias.json", "{}")
            archive.writestr(parent, '{"parent":"demo:block/not_a_parent"}')
            archive.writestr(texture, '{"textures":{"all":"demo:block/not_a_texture"}}')
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        manifest = self.world / "pins.json"
        manifest.write_text(json.dumps({"schema": 1, "releases": [
            {"namespace": "demo", "jar": jar.name, "sha256": digest}
        ]}))
        result = assets.manifest_review(manifest, [valid, alias, parent, texture])
        self.assertEqual([(row["status"], row.get("reference")) for row in result["models"]], [
            ("source-references-present", None),
            ("missing-source-reference", alias),
            ("missing-source-reference", block + "not_a_parent.json"),
            ("missing-source-reference", "assets/demo/textures/block/not_a_texture.png"),
        ])
        with self.assertRaisesRegex(ValueError, "no pinned release for model namespace"):
            assets.manifest_review(manifest, ["assets/other/models/block/alias.json"])
        with self.assertRaisesRegex(ValueError, "safe assets/"):
            assets.source_review(jar, digest, [valid])
