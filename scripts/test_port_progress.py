"""Run with python scripts/test_port_progress.py. No network or game files needed."""
import hashlib
import importlib
import io
import json
import os
import stat
import struct
import unittest
import zipfile
from contextlib import chdir, nullcontext, redirect_stderr, redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

progress = importlib.import_module("port-progress")


def release(identifier, number, day, channel="release", status="listed"):
    return {"id": identifier, "version_number": number, "version_type": channel, "status": status,
            "date_published": f"2026-01-{day:02}T00:00:00Z", "game_versions": ["1.20.1"],
            "loaders": ["forge"], "files": [{"primary": False, "filename": "sources.jar"},
                                           {"primary": True, "filename": "mod.jar", "hashes": {"sha512": "abc"}}]}


class ReleaseChecks(unittest.TestCase):
    def test_epic_knights_counts_registered_items_instead_of_leftover_ingot_labels(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as jar:
            names = ("steel_ingot", "bronze_ingot", "silver_ingot", "tin_ingot")
            jar.writestr("assets/magistuarmory/lang/en_us.json",
                         json.dumps({f"item.magistuarmory.{name}": name for name in names}))
        self.assertEqual(progress.original(archive, "magistuarmory"),
                         {("item", "steel_ingot"), ("item", "cat_ears_decoration")})

    def test_newest_listed_stable_by_date_across_minecraft_versions(self):
        old = release("old", "26.3-5", 1)
        old.update(game_versions=["26.3"], loaders=["fabric"])
        versions = [release("preview", "6", 5, "beta"), old, release("hidden", "7", 4, status="unlisted"),
                    release("latest", "1.20.1-2", 3), release("older", "3", 2)]
        row = progress.release_status("example", "26.3-5", versions)
        self.assertEqual((row["status"], row["id"], row["minecraft"]), ("different", "latest", ["1.20.1"]))
        self.assertEqual((row["filename"], row["sha512"]), ("mod.jar", "abc"))

    def test_only_a_unique_pin_can_be_current(self):
        versions = [release("a", "1", 1), release("b", "1", 2)]
        for pin, expected in [("b", "current"), ("a", "different"), ("1", "ambiguous-pin"),
                              ("removed", "missing-pin"), (None, "unpinned")]:
            with self.subTest(pin=pin):
                self.assertEqual(progress.release_status("example", pin, versions)["status"], expected)
        newer = versions + [release("c", "2", 3)]
        self.assertEqual(progress.release_status("example", "1", newer)["status"], "different")
        preview = release("preview", "2", 3, "alpha")
        self.assertEqual(progress.release_status("example", "2", [preview])["status"], "no-stable-release")

    def test_repeated_number_shows_each_loader_and_exact_build(self):
        fabric = release("fabric-id", "1", 1)
        fabric.update(loaders=["fabric"], game_versions=["1.21"])
        row = progress.release_status("example", "1", [fabric, release("forge-id", "1", 2)])
        self.assertEqual(row["matches"], [
            {"id": "fabric-id", "loaders": ["fabric"], "minecraft": ["1.21"]},
            {"id": "forge-id", "loaders": ["forge"], "minecraft": ["1.20.1"]},
        ])

    def test_shared_crate_reports_partial_failure_without_downloading_jars(self):
        ports = [("A", "first", "1", "a", "shared"), ("B", "second", "2", "b", "shared"),
                 ("C", None, None, "c", "manual"), ("D", "other", "3", "d", "other")]
        output = io.StringIO()
        with patch.object(progress, "PORTS", ports), redirect_stdout(output), patch.object(
            progress, "get", side_effect=[OSError("offline"), json.dumps([release("ok", "2", 1)])]
        ) as get:
            self.assertEqual(progress.check_releases(["shared", "manual", "--json"]), 1)
        self.assertEqual([row["status"] for row in json.loads(output.getvalue())], ["error", "current", "manual"])
        self.assertEqual([call.args[0] for call in get.call_args_list],
                         [f"https://api.modrinth.com/v2/project/{slug}/version" for slug in ("first", "second")])

    def test_unknown_selection_fails_before_lookup(self):
        with patch.object(progress, "get") as get, redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            progress.check_releases(["unknown-crate"])
        get.assert_not_called()



class RegistryCatalogChecks(unittest.TestCase):
    @staticmethod
    def fixture(root, registries=None, **overrides):
        root = Path(root)
        file = root / "scripts/registry-catalogs/demo-1.json"
        file.parent.mkdir(parents=True, exist_ok=True)
        registries = registries if registries is not None else {
            "block": ["machine"], "item": ["machine"], "entity": ["unlocalized_creature"],
        }
        raw = json.dumps(registries).encode("utf-8")
        file.write_bytes(raw)
        source = {"kind": "public-literal-registry-source", "repository": "example/source",
                  "revision": "a" * 40, "version_blob": "b" * 40,
                  "registry_blobs": {"block": "c" * 40, "item": "d" * 40, "entity": "e" * 40}}
        spec = {"namespace": "demo", "slug": "demo-mod", "release": "1", "release_id": "AbCd1234",
                "file": "scripts/registry-catalogs/demo-1.json",
                "sha256": hashlib.sha256(raw).hexdigest(), "source": source, **overrides}
        index = root / progress.REGISTRY_INDEX
        index.write_text(json.dumps({"version": 1, "catalogs": {"demo": spec}}), encoding="utf-8")
        return spec

    @staticmethod
    def fake_archive(path, values):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr(path, json.dumps(values))
        return archive

    def test_verified_registry_catalog_never_opens_release_archive(self):
        with TemporaryDirectory() as root:
            spec = self.fixture(root)
            with patch.object(progress, "jar_for", side_effect=AssertionError("unexpected archive")) as jar:
                for pin in ("1", "AbCd1234"):
                    keys, basis = progress.release_content("demo-mod", pin, "demo", root=Path(root), cached_only=True)
                    self.assertEqual(keys, {("block", "machine"), ("item", "machine"),
                                            ("entity", "unlocalized_creature")})
                    self.assertEqual(basis["content_basis"], "registry-catalog")
                    self.assertEqual(basis["release_id"], "AbCd1234")
                    self.assertEqual(basis["catalog_sha256"], spec["sha256"])
                    self.assertEqual(basis["catalog_source"], spec["source"])
                    result = progress.coverage(keys, lambda kind, name: kind != "entity")
                    self.assertEqual((result["done"], result["total"]), (2, 3))
                    self.assertEqual(result["missing"], [["entity", "unlocalized_creature"]])
                jar.assert_not_called()

    def test_different_release_is_explicit_label_estimate_and_cannot_auto_complete(self):
        with TemporaryDirectory() as root:
            self.fixture(root)
            archive = self.fake_archive("assets/demo/lang/en_us.json", {
                "item.demo.machine": "machine", "item.demo.tooltip": "description",
            })
            with patch.object(progress, "jar_for", return_value=nullcontext((archive, "AbCd1234", "a" * 128))) as jar:
                keys, basis = progress.release_content("demo-mod", "2", "demo", root=Path(root))
            jar.assert_called_once_with("demo-mod", "2", cached_only=False)
            self.assertEqual(keys, {("item", "machine"), ("item", "tooltip")})
            self.assertEqual(basis, {"content_basis": "language-label-estimate", "release_pin": "2",
                                     "release_id": "AbCd1234", "release_sha512": "a" * 128})
            self.assertFalse(progress.measured_complete({"done": 2, "total": 2, **basis}))
            self.assertTrue(progress.measured_complete({"done": 3, "total": 3, "content_basis": "registry-catalog"}))

            recipe_archive = self.fake_archive("data/demo/recipe/example.json", {})
            with patch.object(progress, "jar_for", return_value=nullcontext((recipe_archive, "AbCd1234", "a" * 128))) as jar:
                keys, basis = progress.release_content("demo-mod", "2", "demo", root=Path(root))
            jar.assert_called_once()
            self.assertEqual(keys, {("recipe", "example")})
            self.assertEqual(basis["content_basis"], "recipe-files")

    def test_recipe_file_coverage_uses_the_original_namespace_and_complete_tail(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as jar:
            for name in ("data/demo/recipe/outer/recipe/widget.json",
                         "data/demo/recipes/legacy.json",
                         "data/demo/recipe/missing.json",
                         "data/demo/recipe/ghost.json",
                         "data/other/recipe/foreign_only.json"):
                jar.writestr(name, "{}")
        keys = progress.original(archive, "demo")
        self.assertEqual(keys, {
            ("recipe", "outer/recipe/widget"), ("recipe", "legacy"),
            ("recipe", "missing"), ("recipe", "ghost"),
        })
        basis = {"content_basis": "recipe-files"}
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            mods = root / "mods"
            port = mods / "demo"
            data = port / "resources/data"
            files = [
                data / "demo/recipe/outer/recipe/widget.json",
                data / "demo/recipes/legacy.json",
                data / "demo/recipe/legacy.json",  # same logical ID
                data / "other/recipe/missing.json",
                data / "demo/recipe_backup/missing.json",
            ]
            for path in files:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("{}", encoding="utf-8")
            (data / "demo/recipe/ghost.json").mkdir()
            source = port / "src/lib.rs"
            source.parent.mkdir()
            source.write_text('const ID: &str = "demo:machine";', encoding="utf-8")
            has = progress.port_has("demo", mods, namespace="demo")
            self.assertTrue(has("item", "machine"))
            self.assertTrue(has("recipe", "outer/recipe/widget"))
            self.assertFalse(has("recipe", "widget"))
            self.assertTrue(has("recipe", "legacy"))
            self.assertFalse(has("recipe", "missing"))
            self.assertFalse(has("recipe", "ghost"))
            result = progress.coverage(keys, has)
            self.assertEqual((result["done"], result["total"]), (2, 4))
            self.assertEqual(result["missing"], [["recipe", "ghost"], ["recipe", "missing"]])
            self.assertFalse(progress.measured_complete(result | basis))

            # The public reporting path must use that same original namespace,
            # and must not silently mark the otherwise finished mechanics done.
            ports = [("Demo", "demo-mod", "1", "demo", "demo")]
            with (chdir(root), patch.object(progress, "PORTS", ports),
                  patch.object(progress, "statuses", return_value={"Demo": "doing"}),
                  patch.object(progress, "scenario_counts", return_value={}),
                  patch.object(progress, "mechanics", return_value={"Demo": {"done": 1, "total": 1}}),
                  patch.object(progress, "release_content", return_value=(keys, basis)) as content):
                measured = progress.measure(cached_only=True)[0]
            content.assert_called_once_with("demo-mod", "1", "demo", cached_only=True)
            self.assertEqual(measured["missing"], result["missing"])
            self.assertEqual(measured["state"], "doing")

    def test_recipe_file_coverage_does_not_admit_a_linked_recipe_file_or_root(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            mods = root / "mods"
            data = mods / "demo/resources/data/demo"
            recipe = data / "recipe"
            recipe.mkdir(parents=True)
            outside = root / "outside"
            outside.mkdir()
            source = outside / "foreign.json"
            source.write_text("{}", encoding="utf-8")
            try:
                (recipe / "linked.json").symlink_to(source)
                (data / "recipes").symlink_to(outside, target_is_directory=True)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"symlinks unavailable: {error}")
            with self.assertRaisesRegex(ValueError, "linked or indirect recipe inventory"):
                progress.port_has("demo", mods, namespace="demo")
            (data / "recipes").unlink()
            self.assertFalse(progress.port_has("demo", mods, namespace="demo")("recipe", "linked"))

    def test_port_source_inventory_refuses_linked_declarations_and_skips_linked_subtrees(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            mods = root / "mods"
            port = mods / "demo"
            src = port / "src"
            src.mkdir(parents=True)
            (src / "lib.rs").write_text('const ID: &str = "demo:ordinary";', encoding="utf-8")
            (port / "build.rs").write_text('const ID: &str = "demo:build_marker";', encoding="utf-8")
            (src / "catalog.json").write_text('{"id":"demo:embedded"}', encoding="utf-8")
            recipe = port / "resources/data/demo/recipe"
            recipe.mkdir(parents=True)
            (recipe / "own.json").write_text("{}", encoding="utf-8")
            outside = root / "outside"
            outside.mkdir()
            other_rs = outside / "foreign.rs"
            other_json = outside / "foreign.json"
            other_rs.write_text('const ID: &str = "demo:borrowed";', encoding="utf-8")
            other_json.write_text('{"id":"demo:foreign_embedded"}', encoding="utf-8")
            links = (src / "linked_tree", recipe / "linked_tree")
            try:
                for link in links:
                    link.symlink_to(outside, target_is_directory=True)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"symlinks unavailable: {error}")

            read_text = Path.read_text
            scandir = os.scandir

            def owned_read(path, *args, **kwargs):
                self.assertTrue(path.is_relative_to(port), path)
                self.assertNotIn(path.name, ("linked.rs", "linked.json"))
                self.assertFalse(any(path.is_relative_to(link) for link in links), path)
                return read_text(path, *args, **kwargs)

            def owned_scan(path):
                path = Path(path)
                self.assertTrue(path.is_relative_to(port), path)
                self.assertFalse(any(path.is_relative_to(link) for link in links), path)
                return scandir(path)

            with (patch.object(Path, "read_text", owned_read),
                  patch.object(progress.os, "scandir", owned_scan)):
                has = progress.port_has("demo", mods, namespace="demo")
                for item in ("ordinary", "build_marker", "embedded"):
                    self.assertTrue(has("item", item), item)
                self.assertTrue(has("recipe", "own"))
                self.assertFalse(has("item", "borrowed"))
                self.assertFalse(has("item", "foreign_embedded"))
                self.assertFalse(has("recipe", "linked_tree/foreign"))

                for leaf, target, message in [
                    (src / "linked.rs", other_rs, "source inventory"),
                    (src / "linked.json", other_json, "embedded source inventory"),
                ]:
                    with self.subTest(leaf=leaf):
                        leaf.symlink_to(target)
                        try:
                            with self.assertRaisesRegex(ValueError, "linked or indirect " + message):
                                progress.port_has("demo", mods, namespace="demo")
                        finally:
                            leaf.unlink()

    def test_port_source_inventory_refuses_linked_crate_before_enumeration(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            mods = root / "mods"
            mods.mkdir()
            outside = root / "unrelated"
            outside.mkdir()
            (outside / "foreign.rs").write_text('const ID: &str = "demo:foreign";', encoding="utf-8")
            try:
                (mods / "demo").symlink_to(outside, target_is_directory=True)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"symlinks unavailable: {error}")
            with (patch.object(progress.os, "scandir", side_effect=AssertionError("enumerated link")),
                  patch.object(Path, "read_text", side_effect=AssertionError("source read")),
                  self.assertRaisesRegex(ValueError, "linked or indirect source inventory")):
                progress.port_has("demo", mods, namespace="demo")

    def test_generated_declaration_refuses_linked_source_root_before_open(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            mods = root / "mods"
            crate = mods / "create"
            crate.mkdir(parents=True)
            outside = root / "other-source"
            outside.mkdir()
            (outside / "decor_slab_data.rs").write_text('("bad_slab", "x"),', encoding="utf-8")
            try:
                (crate / "src").symlink_to(outside, target_is_directory=True)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"symlinks unavailable: {error}")
            scandir = os.scandir

            def owned_scan(path):
                self.assertEqual(Path(path), crate)
                return scandir(path)

            with (patch.object(Path, "read_text", side_effect=AssertionError("source read")),
                  patch.object(progress.os, "scandir", owned_scan),
                  self.assertRaisesRegex(ValueError, "linked or indirect source inventory")):
                progress.port_has("create", mods, namespace="create")

    @unittest.skipUnless(hasattr(os, "mkfifo"), "FIFO unavailable")
    def test_port_source_inventory_rejects_special_file_before_reading(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            mods = root / "mods"
            src = mods / "demo/src"
            src.mkdir(parents=True)
            for name, label in [("special.rs", "source inventory"), ("special.json", "embedded source inventory")]:
                with self.subTest(name=name):
                    path = src / name
                    os.mkfifo(path)
                    try:
                        with (patch.object(Path, "read_text", side_effect=AssertionError("source read")),
                              self.assertRaisesRegex(ValueError, "not a regular file in " + label)):
                            progress.port_has("demo", mods, namespace="demo")
                    finally:
                        path.unlink()

    def test_inventory_metadata_recognizes_windows_reparse_attribute(self):
        class Info:
            st_mode = stat.S_IFDIR
            st_file_attributes = stat.FILE_ATTRIBUTE_REPARSE_POINT

        self.assertTrue(progress._linked_inventory_stat(Info()))
        Info.st_file_attributes = 0
        self.assertFalse(progress._linked_inventory_stat(Info()))

    def test_matching_catalog_fails_closed_on_digest_schema_identity_or_path_mismatch(self):
        for overrides, error in [
            ({"sha256": "0" * 64}, "digest mismatch"),
            ({"namespace": "foreign"}, "specification"),
            ({"slug": "other-project"}, "project mismatch"),
            ({"file": "../not-a-repository-catalog.json"}, "specification"),
            ({"file": "scripts/registry-catalogs/missing.json"}, "not a regular"),
            ({"source": {"revision": "unpinned"}}, "specification"),
        ]:
            with self.subTest(overrides=overrides), TemporaryDirectory() as root:
                self.fixture(root, **overrides)
                with patch.object(progress, "jar_for") as jar, self.assertRaisesRegex(ValueError, error):
                    progress.release_content("demo-mod", "1", "demo", root=Path(root))
                jar.assert_not_called()
        for incorrect in [
            {"block": ["duplicate", "duplicate"], "item": [], "entity": []},
            {"block": ["foreign:item"], "item": [], "entity": []},
            {"block": ["has space"], "item": [], "entity": []},
            {"block": [7], "item": [], "entity": []},
            {"block": ["machine"], "item": []},
            {"block": [], "item": [], "entity": []},
        ]:
            with self.subTest(registries=incorrect), TemporaryDirectory() as root:
                self.fixture(root, incorrect)
                with patch.object(progress, "jar_for") as jar, self.assertRaises(ValueError):
                    progress.release_content("demo-mod", "1", "demo", root=Path(root))
                jar.assert_not_called()

    def test_duplicate_json_catalog_keys_refuse(self):
        with TemporaryDirectory() as root:
            root = Path(root)
            self.fixture(root)
            index = root / progress.REGISTRY_INDEX
            index.write_text('{"version":1,"catalogs":{"demo":null,"demo":null}}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "duplicate JSON"):
                progress.catalog_spec("demo-mod", "1", "demo", root=root)
            spec = self.fixture(root)
            raw = b'{"block":["first"],"block":["second"],"item":[],"entity":[]}'
            (root / spec["file"]).write_bytes(raw)
            index.write_text(json.dumps({"version": 1, "catalogs": {"demo": {
                **spec, "sha256": hashlib.sha256(raw).hexdigest(),
            }}}), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "duplicate JSON"):
                progress.release_content("demo-mod", "1", "demo", root=root)

    def test_catalog_symlink_refuses_even_with_matching_bytes(self):
        with TemporaryDirectory() as root:
            root = Path(root)
            spec = self.fixture(root)
            target = root / spec["file"]
            other = root / "original.json"
            target.rename(other)
            try:
                target.symlink_to(other)
            except (OSError, NotImplementedError):
                self.skipTest("platform does not permit test symlinks")
            with self.assertRaisesRegex(ValueError, "not a regular"):
                progress.release_content("demo-mod", "1", "demo", root=root)

    def test_catalog_linked_ancestor_refuses(self):
        with TemporaryDirectory() as root:
            root = Path(root)
            self.fixture(root)
            target = root / "scripts/registry-catalogs"
            alternate = root / "another-catalog-directory"
            target.rename(alternate)
            try:
                target.symlink_to(alternate, target_is_directory=True)
            except (OSError, NotImplementedError):
                self.skipTest("platform does not permit test symlinks")
            with self.assertRaisesRegex(ValueError, "not a regular"):
                progress.release_content("demo-mod", "1", "demo", root=root, cached_only=True)

    def test_cache_only_uses_verified_release_not_download(self):
        with TemporaryDirectory() as root:
            root = Path(root)
            self.fixture(root)
            cache = root / "cache"
            raw = self.fake_archive("data/demo/recipe/example.json", {}).getvalue()
            version = release("BuildTwo", "2", 2)
            version["files"] = [{"primary": True, "filename": "exact.jar",
                                 "hashes": {"sha512": hashlib.sha512(raw).hexdigest()},
                                 "url": "https://example.invalid/must-not-fetch.jar"}]
            with patch.object(progress, "JARS", cache), patch.object(
                    progress, "project_versions", return_value=[version]) as metadata, patch.object(
                    progress, "get", side_effect=AssertionError("archive acquisition")) as get:
                keys, basis = progress.release_content("demo-mod", "2", "demo", root=root, cached_only=True)
                self.assertIsNone(keys)
                self.assertEqual(basis["content_basis"], "unavailable")
                self.assertIn("no preexisting", basis["content_reason"])
                metadata.assert_not_called()
                self.assertFalse(cache.exists())

                cache.mkdir()
                (cache / "unrelated.jar").write_bytes(b"unrelated")
                keys, basis = progress.release_content("demo-mod", "2", "demo", root=root, cached_only=True)
                self.assertIsNone(keys)
                self.assertIn("not cached", basis["content_reason"])
                self.assertFalse((cache / "exact.jar").exists())

                (cache / "exact.jar").write_bytes(b"wrong bytes")
                keys, basis = progress.release_content("demo-mod", "2", "demo", root=root, cached_only=True)
                self.assertIsNone(keys)
                self.assertIn("digest mismatch", basis["content_reason"])
                self.assertEqual((cache / "exact.jar").read_bytes(), b"wrong bytes")

                (cache / "exact.jar").write_bytes(raw)
                keys, basis = progress.release_content("demo-mod", "2", "demo", root=root, cached_only=True)
                self.assertEqual(keys, {("recipe", "example")})
                self.assertEqual(basis["content_basis"], "recipe-files")
                self.assertEqual(basis["release_id"], "BuildTwo")
                self.assertEqual(basis["release_sha512"], hashlib.sha512(raw).hexdigest())
                self.assertEqual((cache / "exact.jar").read_bytes(), raw)
                get.assert_not_called()

    def test_exact_cached_archive_with_unreadable_language_entry_is_unavailable(self):
        raw = self.fake_archive("assets/demo/lang/en_us.json", {"item.demo.neutral": "Neutral"}).getvalue()
        local, central = raw.index(b"PK\x03\x04"), raw.index(b"PK\x01\x02")
        variants = {}
        for label, fields in {
            "encrypted": [(local + 6, 1), (central + 8, 1)],
            "unsupported compression": [(local + 8, 99), (central + 10, 99)],
        }.items():
            damaged = bytearray(raw)
            for offset, value in fields:
                struct.pack_into("<H", damaged, offset, value)
            variants[label] = (bytes(damaged), RuntimeError)
        for label, invalid in [("null language", None), ("array of labels", ["item.demo.fabricated"])]:
            variants[label] = (self.fake_archive("assets/demo/lang/en_us.json", invalid).getvalue(), ValueError)
        with TemporaryDirectory() as root:
            root = Path(root)
            self.fixture(root)
            cache = root / "cache"
            cache.mkdir()
            path = cache / "exact.jar"
            for label, (damaged, error) in variants.items():
                with self.subTest(label=label):
                    # Actual reader/metadata errors, not a mocked parser. The published hash still matches.
                    with self.assertRaises(error):
                        progress.original(io.BytesIO(damaged), "demo")
                    path.write_bytes(damaged)
                    version = release("BuildTwo", "2", 2)
                    version["files"] = [{"primary": True, "filename": path.name,
                                         "hashes": {"sha512": hashlib.sha512(damaged).hexdigest()}}]
                    with patch.object(progress, "JARS", cache), patch.object(
                            progress, "project_versions", return_value=[version]), patch.object(
                            progress, "get", side_effect=AssertionError("archive acquisition")) as get:
                        keys, basis = progress.release_content("demo-mod", "2", "demo", root=root, cached_only=True)
                    get.assert_not_called()
                    self.assertIsNone(keys)
                    self.assertEqual(basis["content_basis"], "unavailable")
                    self.assertIn("could not be read", basis["content_reason"])
                    self.assertEqual(path.read_bytes(), damaged)
                    self.assertFalse(progress.measured_complete({**basis, "state": "done"}))

    def test_missing_or_ambiguous_release_never_falls_back_to_another_build(self):
        with TemporaryDirectory() as root:
            root = Path(root)
            self.fixture(root)
            cache = root / "cache"
            cache.mkdir()
            (cache / "mod.jar").write_bytes(b"must not open")
            versions = [release("BuildTwo", "2", 2), release("OtherTwo", "2", 3)]
            with patch.object(progress, "JARS", cache), patch.object(
                    progress, "project_versions", return_value=versions), patch.object(
                    progress, "original", side_effect=AssertionError("wrong archive")) as original, patch.object(
                    progress, "get", side_effect=AssertionError("unexpected archive acquisition")) as get:
                for pin in ("2", "removed", None):
                    for cached_only in (False, True):
                        with self.subTest(pin=pin, cached_only=cached_only):
                            keys, basis = progress.release_content("demo-mod", pin, "demo", root=root,
                                                                   cached_only=cached_only)
                            self.assertIsNone(keys)
                            self.assertEqual(basis["content_basis"], "unavailable")
                            self.assertIn("missing or ambiguous", basis["content_reason"])
                original.assert_not_called()
                get.assert_not_called()
            self.assertEqual(progress.pinned_release("BuildTwo", versions)["id"], "BuildTwo")
            self.assertEqual(progress.pinned_release("2", versions[:1])["id"], "BuildTwo")

    def test_unavailable_denominator_stays_unmeasured_and_mechanics_cannot_promote(self):
        with TemporaryDirectory() as directory, chdir(directory):
            root = Path(directory)
            self.fixture(root)
            (root / "mods/demo").mkdir(parents=True)
            ports = [("Demo", "demo-mod", "2", "demo", "demo")]
            checklist = {"Demo": {"done": 1, "total": 1}}
            with patch.object(progress, "PORTS", ports), patch.object(progress, "statuses", return_value={
                    "Demo": "doing"}), patch.object(progress, "mechanics", return_value=checklist), patch.object(
                    progress, "scenario_counts", return_value={}), patch.object(
                    progress, "project_versions", side_effect=AssertionError("empty cache must not lookup")), patch.object(
                    progress, "get", side_effect=AssertionError("unexpected archive acquisition")), patch.object(
                    progress, "port_has", side_effect=AssertionError("unavailable source must not count")):
                measured = progress.measure(cached_only=True)[0]
            self.assertEqual(measured["state"], "doing")
            self.assertEqual(measured["content_basis"], "unavailable")
            self.assertNotIn("total", measured)
            self.assertNotIn("done", measured)
            self.assertFalse(progress.measured_complete(measured))
            self.assertEqual(progress.pct({**measured, "state": "done"}), 0.0)
            self.assertIn("content unavailable", progress.svg([measured]))

    def test_pinned_cataclysm_facts_exclude_labels_and_keep_unlocalized_registrations(self):
        with patch.object(progress, "jar_for", side_effect=AssertionError("no original archive")) as jar:
            keys, basis = progress.release_content("l_enders-cataclysm", "3.33", "cataclysm")
        jar.assert_not_called()
        self.assertEqual({kind: sum(k == kind for k, _ in keys) for kind in progress.REGISTRY_KINDS},
                         {"block": 134, "item": 284, "entity": 103})
        self.assertEqual(basis["release_id"], "PsPYpoCC")
        self.assertEqual(basis["catalog_source"]["revision"], "025834103d897b723de7e56b890313949606bb98")
        self.assertIn(("block", "door_of_seal"), keys)
        self.assertNotIn(("block", "door_of_seal_part"), keys)
        self.assertNotIn(("item", "shift_desc"), keys)
        self.assertNotIn(("item", "nameless_sorcerer_spawn_egg"), keys)
        self.assertNotIn(("item", "onyx_spawn_egg"), keys)
        self.assertNotIn(("entity", "nameless_sorcerer"), keys)
        self.assertNotIn(("entity", "onyx"), keys)
        # Existing catalog stays in the mod tree (outside the Scripts sparse checkout).
        legendary = progress.catalog_spec("legendary-monsters", "2.2.4", "legendary_monsters")
        self.assertEqual(legendary["release_id"], "zkH9rSlF")
        self.assertEqual(legendary["source"]["revision"], "c0f71e72f2f88ed0d639b8e582bbba27729c2ad0")

    def test_historical_private_count_remains_estimate_until_matching_catalog_refresh(self):
        spec = {"release_id": "AbCd1234", "sha256": "0" * 64, "source": {"revision": "a" * 40}}
        old = {"done": 370, "total": 384, "commit": "historic"}
        inventory = {("block", "machine"), ("item", "machine"), ("entity", "creature")}
        with patch.object(progress, "catalog_spec", return_value=spec), patch.object(
                progress, "catalog_keys", return_value=inventory) as keys:
            legacy = progress.private_measurement(old, "demo-mod", "1", "demo")
            self.assertEqual((legacy["done"], legacy["total"]), (370, 384))
            self.assertEqual(legacy["content_basis"], "historical-label-estimate")
            self.assertTrue(legacy["registry_catalog_available"])
            self.assertFalse(progress.measured_complete({**legacy, "done": 384}))
            exact = {**old, "done": 2, "total": 3,
                     "content_basis": "registry-catalog", "release_id": spec["release_id"],
                     "catalog_sha256": spec["sha256"], "catalog_source": spec["source"], "release_pin": "1"}
            self.assertEqual(progress.private_measurement(exact, "demo-mod", "1", "demo"), exact)
            for mismatch in ({"catalog_sha256": "1" * 64}, {"total": 4}, {"catalog_source": {}}):
                stale = progress.private_measurement({**exact, **mismatch}, "demo-mod", "1", "demo")
                self.assertEqual(stale["content_basis"], "historical-registry-catalog")
                self.assertFalse(progress.measured_complete({**stale, "done": stale["total"]}))
            with self.assertRaisesRegex(ValueError, "private content counts"):
                progress.private_measurement({**exact, "done": 4}, "demo-mod", "1", "demo")
            self.assertEqual(keys.call_count, 5)

    def test_release_check_uses_exact_catalog_build_id_not_ambiguous_version(self):
        output = io.StringIO()
        versions = [release("PsPYpoCC", "3.33", 1), release("OtherBuild", "3.33", 2)]
        with redirect_stdout(output), patch.object(progress, "project_versions", return_value=versions):
            self.assertEqual(progress.check_releases(["l_enders-cataclysm", "--json"]), 0)
        row = json.loads(output.getvalue())[0]
        self.assertEqual(row["status"], "different")
        self.assertEqual([match["id"] for match in row["matches"]], ["PsPYpoCC"])



class RecipeCatalogChecks(unittest.TestCase):
    SLUG = "create-copper-zinc"
    NS = "create_copper_and_zinc"
    PIN = "synthetic-pin"
    BUILD = "Demo1234"

    def fixture(self, root, names=None, *, receipt_overrides=None, spec_overrides=None):
        source = {"kind": "project-owner-recipe-receipt", "repository": "devmogged/moddedMC-rust",
                  "revision": "a" * 40, "recipe_tree": "b" * 40,
                  "recipe_path": f"mods/{self.SLUG}/resources/data/{self.NS}/recipe",
                  "issue": 1, "pull_request": 2, "comments": [3, 4]}
        identity = {"namespace": self.NS, "slug": self.SLUG, "release": self.PIN,
                    "release_id": self.BUILD, "release_sha512": "c" * 128, "source": source}
        path = f"scripts/registry-catalogs/{self.NS}-recipes-{self.BUILD}.json"
        receipt = {**identity, "recipe": names if names is not None else ["legacy", "nested/valid", "missing"]}
        if names is None:
            receipt["recipe"].sort()
        receipt.update(receipt_overrides or {})
        raw = json.dumps(receipt).encode("utf-8")
        file = root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(raw)
        spec = {**identity, "basis": "recipe-files", "file": path, "sha256": hashlib.sha256(raw).hexdigest()}
        spec.update(spec_overrides or {})
        index = root / progress.REGISTRY_INDEX
        index.write_text(json.dumps({"version": 1, "catalogs": {self.NS: spec}}), encoding="utf-8")
        return spec

    def test_owner_recipe_receipts_are_exact_ids_without_archive_or_registry_inference(self):
        with patch.object(progress, "jar_for", side_effect=AssertionError("unexpected archive")) as jar:
            copper, copper_basis = progress.release_content(
                self.SLUG, "2.0.0", self.NS, cached_only=True)
            ultimate, ultimate_basis = progress.release_content(
                "create-ultimate-factory", "pNPvDSxA", "create_ultimate_factory", cached_only=True)
        jar.assert_not_called()
        self.assertEqual(copper, {("recipe", f"{kind}_{mineral}")
                                  for kind in ("crushing", "milling", "mixing")
                                  for mineral in ("asurine", "veridium")})
        self.assertEqual(len(ultimate), 37)
        self.assertTrue(all(kind == "recipe" for kind, _ in ultimate))
        self.assertEqual({name for _, name in ultimate if "/" in name},
                         {"compat/aeronautics_crushing_endstone", "compat/aeronautics_mixing_endstonepowder",
                          "compat/tfmg_crushing_limestone", "compat/wst_crushing_blackstone"})
        for basis, build, digest, tree in [
            (copper_basis, "1Z1LCW5Z",
             "c7aa3c1c35ff7aa232c0627fc9552b845f834c0319c24bf313539bac755c2f3e3a7454"
             "f34b7fd6114b7738598b3aaeb0018775914d3bcbc03f68b797060d3fa9",
             "53fd583a848fb8ebcbd5f85e2f09f26f081d8227"),
            (ultimate_basis, "pNPvDSxA",
             "393af438b47af480a4e586a06a2d1fb209946a9c95716c79a2f106ee36b44de2f81138"
             "f036ec5a6ec1256a63e84e919d5e27cc9e88d433585f736edb7ea80a5a",
             "7c3f3fbc8e78b210cd1762982c24b9696ec0c944"),
        ]:
            self.assertEqual(basis["content_basis"], "recipe-files")
            self.assertEqual(basis["release_id"], build)
            self.assertEqual(basis["release_sha512"], digest)
            self.assertEqual(basis["catalog_source"]["recipe_tree"], tree)
            self.assertEqual(basis["catalog_source"]["kind"], "project-owner-recipe-receipt")

    def test_recipe_catalog_recomputes_current_namespace_and_full_tail_not_private_counts(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            spec = self.fixture(root)
            data = root / "mods" / self.SLUG / "resources/data"
            files = [data / self.NS / "recipe/nested/valid.json",
                     data / self.NS / "recipes/legacy.json",
                     data / self.NS / "recipe/legacy.json",
                     data / "foreign/recipe/missing.json",
                     data / self.NS / "recipe_backup/missing.json",
                     data / self.NS / "recipe/other/missing.json"]
            for file in files:
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text("{}", encoding="utf-8")
            # A stale private count cannot replace the recomputed public recipe-file coverage.
            private = root / progress.PRIVATE_FILE
            private.parent.mkdir(parents=True)
            private.write_text('{"Demo":{"done":3,"total":3,"commit":"historic"}}', encoding="utf-8")
            ports = [("Demo", self.SLUG, self.PIN, self.NS, self.SLUG)]
            with (chdir(root), patch.object(progress, "PORTS", ports),
                  patch.object(progress, "statuses", return_value={"Demo": "doing"}),
                  patch.object(progress, "scenario_counts", return_value={}),
                  patch.object(progress, "mechanics", return_value={"Demo": {"done": 1, "total": 1}}),
                  patch.object(progress, "jar_for", side_effect=AssertionError("unexpected archive")) as jar):
                port = progress.measure(cached_only=True)[0]
                self.assertEqual((port["done"], port["total"], port["missing"], port["state"]),
                                 (2, 3, [["recipe", "missing"]], "doing"))
                self.assertEqual(port["content_basis"], "recipe-files")
                self.assertEqual(port["catalog_sha256"], spec["sha256"])
                self.assertNotIn("private", port)
                (data / self.NS / "recipe/missing.json").write_text("{}", encoding="utf-8")
                port = progress.measure(cached_only=True)[0]
                self.assertEqual((port["done"], port["total"], port["missing"], port["state"]),
                                 (3, 3, [], "done"))
                (root / spec["file"]).unlink()
                port = progress.measure(cached_only=True)[0]
                self.assertEqual((port["content_basis"], port["state"]), ("unavailable", "doing"))
                self.assertFalse({"done", "total", "missing", "private"}.intersection(port))
                jar.assert_not_called()

    def test_recipe_catalog_pin_identity_digest_path_and_absence_never_fall_back(self):
        for overrides in [
            {"sha256": "0" * 64}, {"namespace": "foreign"}, {"slug": "foreign"},
            {"release_id": "other123"}, {"release_sha512": "d" * 128},
            {"release_sha512": "short"}, {"file": "../outside.json"},
            {"source": {"revision": "unpinned"}}, {"basis": "registry-catalog"},
        ]:
            with self.subTest(overrides=overrides), TemporaryDirectory() as temp:
                root = Path(temp).resolve()
                self.fixture(root, spec_overrides=overrides)
                with patch.object(progress, "jar_for") as jar:
                    keys, basis = progress.release_content(self.SLUG, self.PIN, self.NS, root=root)
                    self.assertIsNone(keys)
                    self.assertEqual(basis["content_basis"], "unavailable")
                    jar.assert_not_called()
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            spec = self.fixture(root)
            index = root / progress.REGISTRY_INDEX
            with patch.object(progress, "jar_for") as jar:
                for slug, pin, ns in [
                    (self.SLUG, "different", self.NS), (self.SLUG, self.PIN, "foreign"),
                    ("foreign", self.PIN, self.NS),
                ]:
                    keys, basis = progress.release_content(slug, pin, ns, root=root, cached_only=True)
                    self.assertIsNone(keys)
                    self.assertEqual(basis["content_basis"], "unavailable")
                for missing in ("release_id", "release_sha512", "sha256", "source"):
                    row = dict(spec)
                    del row[missing]
                    index.write_text(json.dumps({"version": 1, "catalogs": {self.NS: row}}), encoding="utf-8")
                    keys, basis = progress.release_content(self.SLUG, self.PIN, self.NS, root=root, cached_only=True)
                    self.assertIsNone(keys)
                    self.assertEqual(basis["content_basis"], "unavailable")
                index.write_text('{"version":1,"catalogs":{}}', encoding="utf-8")
                keys, basis = progress.release_content(self.SLUG, self.PIN, self.NS, root=root)
                self.assertIsNone(keys)
                self.assertEqual(basis["content_basis"], "unavailable")
                self.fixture(root)
                (root / spec["file"]).unlink()
                keys, basis = progress.release_content(self.SLUG, self.PIN, self.NS, root=root)
                self.assertIsNone(keys)
                self.assertEqual(basis["content_basis"], "unavailable")
                jar.assert_not_called()

    def test_rehashed_recipe_receipt_still_requires_identity_and_canonical_unique_ids(self):
        for names, overrides in [
            (["exact"], {"release_sha512": "d" * 128}),
            (["exact"], {"release_id": "other123"}),
            (["exact"], {"namespace": "foreign"}),
            (["exact"], {"source": {"revision": "f" * 40}}),
            (["exact"], {"done": 1}),
            (["duplicate", "duplicate"], {}), (["z", "a"], {}),
            (["nested/../other"], {}), (["nested//other"], {}),
            (["foreign:item"], {}), ([1], {}), ([], {}),
        ]:
            with self.subTest(names=names, overrides=overrides), TemporaryDirectory() as temp:
                root = Path(temp).resolve()
                self.fixture(root, names, receipt_overrides=overrides)
                with patch.object(progress, "jar_for") as jar:
                    keys, basis = progress.release_content(self.SLUG, self.PIN, self.NS, root=root)
                    self.assertIsNone(keys)
                    self.assertEqual(basis["content_basis"], "unavailable")
                    jar.assert_not_called()

    def test_linked_recipe_receipt_unavailable_even_when_bytes_match(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            spec = self.fixture(root)
            path = root / spec["file"]
            other = root / "original.json"
            path.rename(other)
            try:
                path.symlink_to(other)
            except (OSError, NotImplementedError):
                self.skipTest("platform does not permit test symlinks")
            with patch.object(progress, "jar_for") as jar:
                keys, basis = progress.release_content(self.SLUG, self.PIN, self.NS, root=root, cached_only=True)
                self.assertIsNone(keys)
                self.assertEqual(basis["content_basis"], "unavailable")
                jar.assert_not_called()


class RecycleCatalogChecks(unittest.TestCase):
    def fixture(self, root):
        # Source identity is fixed, while the tiny invented ids deliberately
        # share one tail across the two namespaces.
        names = {
            "create": ["create:crushing/other", "create:nested/same"],
            "create_crush_everything": ["create_crush_everything:nested/same",
                                        "create_crush_everything:own"],
        }
        return {
            "version": 1, "kind": "curseforge-project-owner-recipe-receipt",
            "crate": progress.RECYCLE_PORT[4],
            "release": json.loads(json.dumps(progress.RECYCLE_RELEASE)),
            "source": {**json.loads(json.dumps(progress.RECYCLE_SOURCE)),
                       "recipe_roots": [
                           {"namespace": ns,
                            "recipe_path": f"mods/create-recycle/resources/data/{ns}/recipe",
                            "recipe_tree": tree, "recipe_ids": names[ns]}
                           for ns, tree in progress.RECYCLE_ROOTS.items()]},
            "current_tree_observation": {
                "revision": progress.RECYCLE_OBSERVED_REVISION,
                "recipe_roots": [{"namespace": ns, "recipe_tree": tree}
                                 for ns, tree in progress.RECYCLE_ROOTS.items()]},
        }

    def write_receipt(self, root, receipt):
        path = root / progress.RECYCLE_RECEIPT
        path.parent.mkdir(parents=True, exist_ok=True)
        raw = json.dumps(receipt).encode("utf-8")
        path.write_bytes(raw)
        return hashlib.sha256(raw).hexdigest()

    def test_exact_reviewed_recycle_recipe_receipt_is_qualified_not_registry_ids(self):
        keys = progress._recycle_receipt(Path(__file__).resolve().parent.parent)
        self.assertEqual(len(keys), 165)
        self.assertEqual({kind for kind, _ in keys}, {"recipe"})
        self.assertEqual(sum(name.startswith("create:crushing/") for _, name in keys), 162)
        self.assertEqual({name for _, name in keys if name.startswith("create_crush_everything:")},
                         {"create_crush_everything:diamond_from_shards",
                          "create_crush_everything:feather_from_fluff",
                          "create_crush_everything:netherite_from_shards"})
        self.assertEqual(progress.RECYCLE_RELEASE["file_id"], 4714469)
        self.assertEqual(progress.RECYCLE_RELEASE["version"], "1.0.2")
        self.assertEqual(progress.RECYCLE_RELEASE["loader"], "forge")
        self.assertEqual(progress.RECYCLE_RELEASE["minecraft"], "1.20.1")
        self.assertEqual(progress.RECYCLE_RELEASE["tracked_release_sha1"]["digest"],
                         "e388ad4db938eaeddcaac49b49d5997794a3cfc8")
        self.assertEqual(progress.RECYCLE_RELEASE["owner_local_sha512"]["digest"],
                         "782e0f16459df7d73706d7730393536ff95661e7fc1438f0ea7d0a660b37e06f9"
                         "78b3b0b11f7378cd440a32ebd881306dba8a2d37f1562f8227a242aefc9f94f")

    def test_current_recipe_matches_are_crate_and_namespace_scoped_and_do_not_promote(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            digest = self.write_receipt(root, self.fixture(root))
            data = root / "mods/create-recycle/resources/data"
            decoy = root / "mods/create/resources/data"
            present = [
                data / "create/recipe/nested/same.json",
                data / "create/recipes/nested/same.json",  # same qualified id only once
                data / "create_crush_everything/recipe/own.json",
                data / "foreign/recipe/nested/same.json",
                data / "create/recipe/extra.json",
                decoy / "create/recipe/crushing/other.json",
                decoy / "create_crush_everything/recipe/nested/same.json",
            ]
            for file in present:
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text("{}", encoding="utf-8")
            private = root / progress.PRIVATE_FILE
            private.parent.mkdir(parents=True)
            private.write_text(json.dumps({progress.RECYCLE_PORT[0]: {"done": 4, "total": 4}}),
                               encoding="utf-8")
            name = progress.RECYCLE_PORT[0]
            ports = [progress.RECYCLE_PORT, ("Create", None, None, "create", "create")]
            with (chdir(root), patch.object(progress, "PORTS", ports),
                  patch.object(progress, "RECYCLE_RECEIPT_SHA256", digest),
                  patch.object(progress, "statuses", return_value={name: "doing", "Create": "doing"}),
                  patch.object(progress, "scenario_counts", return_value={}),
                  patch.object(progress, "mechanics", return_value={
                      name: {"done": 1, "total": 1}, "Create": {"done": 1, "total": 1}}),
                  patch.object(progress, "jar_for", side_effect=AssertionError("unexpected archive")) as jar,
                  patch.object(progress, "project_versions", side_effect=AssertionError("unexpected lookup")) as lookup):
                port, untouched = progress.measure(cached_only=True)
                self.assertEqual((port["done"], port["total"], port["state"]), (2, 4, "doing"))
                self.assertEqual(port["missing"], [["recipe", "create:crushing/other"],
                                                   ["recipe", "create_crush_everything:nested/same"]])
                self.assertEqual(port["kinds"], {"recipe": [2, 4]})
                self.assertEqual(port["content_basis"], "recipe-files")
                self.assertEqual((port["release_platform"], port["release_file_id"]), ("curseforge", 4714469))
                self.assertEqual(port["catalog_sha256"], digest)
                self.assertNotIn("private", port)
                self.assertNotIn("release_sha512", port)
                self.assertNotIn("total", untouched)
                for relative in ("create/recipe/crushing/other.json",
                                 "create_crush_everything/recipe/nested/same.json"):
                    file = data / relative
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_text("{}", encoding="utf-8")
                port = progress.measure(cached_only=True)[0]
                self.assertEqual((port["done"], port["total"], port["missing"], port["state"]),
                                 (4, 4, [], "doing"))
                # Historical status is independent of this source-file measurement.
                with patch.object(progress, "statuses", return_value={name: "done", "Create": "doing"}):
                    self.assertEqual(progress.measure(cached_only=True)[0]["state"], "done")
                (root / progress.RECYCLE_RECEIPT).unlink()
                port = progress.measure(cached_only=True)[0]
                self.assertEqual((port["content_basis"], port["state"]), ("unavailable", "doing"))
                self.assertFalse({"done", "total", "missing", "kinds", "private"}.intersection(port))
                jar.assert_not_called()
                lookup.assert_not_called()

    def test_manual_selector_digest_and_missing_receipt_fail_unavailable(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            digest = self.write_receipt(root, self.fixture(root))
            with (patch.object(progress, "RECYCLE_RECEIPT_SHA256", digest),
                  patch.object(progress, "jar_for") as jar, patch.object(progress, "project_versions") as lookup):
                for index, wrong in enumerate(("Different name", "fake-modrinth", "2.0",
                                               "foreign", "create")):
                    selector = list(progress.RECYCLE_PORT)
                    selector[index] = wrong
                    with self.subTest(selector=selector):
                        self.assertEqual(progress.recycle_measurement(*selector, root=root)["content_basis"],
                                         "unavailable")
                path = root / progress.RECYCLE_RECEIPT
                path.write_bytes(path.read_bytes() + b" ")
                self.assertEqual(progress.recycle_measurement(*progress.RECYCLE_PORT, root=root)["content_basis"],
                                 "unavailable")
                path.unlink()
                self.assertEqual(progress.recycle_measurement(*progress.RECYCLE_PORT, root=root)["content_basis"],
                                 "unavailable")
                jar.assert_not_called()
                lookup.assert_not_called()

    def test_rehashed_receipt_still_rejects_wrong_identity_paths_and_ids(self):
        for change in (
                lambda receipt: receipt.update(version=True),
                lambda receipt: receipt["release"].update(platform="modrinth"),
                lambda receipt: receipt["release"].update(file_id=1),
                lambda receipt: receipt["release"].update(file_id=4714469.0),
                lambda receipt: receipt["release"].update(version="2.0"),
                lambda receipt: receipt["release"]["tracked_release_sha1"].update(digest="0" * 40),
                lambda receipt: receipt["release"]["owner_local_sha512"].update(digest="0" * 128),
                lambda receipt: receipt["release"]["owner_local_sha512"].update(comment=7385608770.0),
                lambda receipt: receipt["source"].update(revision="a" * 40),
                lambda receipt: receipt["source"].update(pull_request=1252.0),
                lambda receipt: receipt["source"]["comments"].__setitem__(0, 7385608770.0),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_tree="b" * 40),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_path="mods/create/resources/data/create/recipe"),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(namespace="foreign"),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_ids=["create:../escape"]),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_ids=["create:nested//same"]),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_ids=["create:one", "create:one"]),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_ids=["create:z", "create:a"]),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_ids=["foreign:other"]),
                lambda receipt: receipt["source"]["recipe_roots"][0].update(recipe_ids=[]),
                lambda receipt: receipt["current_tree_observation"].update(revision="f" * 40),
        ):
            with TemporaryDirectory() as temp:
                root = Path(temp).resolve()
                receipt = self.fixture(root)
                change(receipt)
                digest = self.write_receipt(root, receipt)
                with (patch.object(progress, "RECYCLE_RECEIPT_SHA256", digest),
                      patch.object(progress, "jar_for") as jar, patch.object(progress, "project_versions") as lookup):
                    port = progress.recycle_measurement(*progress.RECYCLE_PORT, root=root)
                    self.assertEqual(port["content_basis"], "unavailable")
                    self.assertNotIn("total", port)
                    jar.assert_not_called()
                    lookup.assert_not_called()

    def test_linked_manual_receipt_is_unavailable_even_with_correct_hash(self):
        with TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            digest = self.write_receipt(root, self.fixture(root))
            path = root / progress.RECYCLE_RECEIPT
            other = root / "receipt.json"
            path.rename(other)
            try:
                path.symlink_to(other)
            except (OSError, NotImplementedError):
                self.skipTest("platform does not permit test symlinks")
            with patch.object(progress, "RECYCLE_RECEIPT_SHA256", digest), patch.object(progress, "jar_for") as jar:
                self.assertEqual(progress.recycle_measurement(*progress.RECYCLE_PORT, root=root)["content_basis"],
                                 "unavailable")
                jar.assert_not_called()

    def test_curseforge_release_check_remains_manual_without_lookup(self):
        output = io.StringIO()
        with (redirect_stdout(output), patch.object(progress, "project_versions") as lookup,
              patch.object(progress, "jar_for") as jar):
            self.assertEqual(progress.check_releases(["create-recycle", "--json"]), 0)
            self.assertEqual(json.loads(output.getvalue()), [{
                "name": progress.RECYCLE_PORT[0], "slug": None, "crate": "create-recycle",
                "pin": None, "status": "manual"}])
            lookup.assert_not_called()
            jar.assert_not_called()


if __name__ == "__main__":
    unittest.main()
