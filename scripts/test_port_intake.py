"""Exercise the Modrinth intake against local archives and synthetic metadata."""

import contextlib
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_intake as intake
import port_suite


def resource(item):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        recipe = {"type": "minecraft:crafting_shapeless", "ingredients": ["stick"], "result": {"id": item}}
        archive.writestr("data/sample/recipe/sticks.json", json.dumps(recipe))
    return out.getvalue()


def file(blob, *, project="Ab", version="1", path="mods/test.jar", server="required"):
    return dict(path=path, fileSize=len(blob), env=dict(server=server),
                hashes=dict(sha512=hashlib.sha512(blob).hexdigest()),
                downloads=[f"https://cdn.modrinth.com/data/{project}/versions/{version}/Example%20Mod.jar"])


class IntakeTest(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))
        self.output = io.StringIO()
        self.enterContext(contextlib.redirect_stdout(self.output))
        self.enterContext(contextlib.redirect_stderr(self.output))
        self.get = self.enterContext(patch.object(intake.progress, "get", side_effect=AssertionError("network")))
        self.old = resource("paper")
        self.new = resource("book")
        self.jar = Path("local/test.jar")
        self.jar.parent.mkdir()
        self.jar.write_bytes(self.old)

    def pack(self, *entries):
        data = dict(formatVersion=1, game="minecraft", dependencies=dict(minecraft="26.3"), files=entries)
        with zipfile.ZipFile("pack.mrpack", "w") as archive:
            archive.writestr("modrinth.index.json", json.dumps(data))
            archive.writestr("overrides/config/anything.cfg", "ignored")

    def run_pack(self, out, *args, status=0):
        result = intake.main(["--mrpack", "pack.mrpack", "--jars", "local", "--out", "cache/" + out, *args])
        self.assertEqual(result, status, self.output.getvalue())
        return Path("cache", out)

    def test_snapshot_replay_reused_filename_and_paired_suite_manifest(self):
        self.pack(file(self.old), file(self.old, path="mods/graphics.jar", server="unsupported"),
                  file(self.old, path="mods/optional.jar", server="optional"),
                  dict(file(self.old, path="mods/unknown.jar"), downloads=["https://example.org/other.jar"]))
        first = self.run_pack("before")
        lock = first / "intake.lock.json"
        pinned = json.loads(lock.read_bytes())
        self.assertEqual(len(pinned["skipped"]), 3)
        self.assertEqual(pinned["overrides"], ["overrides/config/anything.cfg"])
        self.assertFalse(Path("overrides").exists())
        self.jar.write_bytes(self.new)
        self.pack(file(self.new, version="2"))
        second = self.run_pack("after", "--against", str(lock))
        manifest = port_suite.inputs([second / "changed.json"])
        self.assertEqual(Path(manifest[0]["against"]).read_bytes(), self.old)
        self.assertEqual(Path(manifest[0]["jar"]).read_bytes(), self.new)
        self.assertEqual(intake.main(["--locked", str(lock), "--against", str(lock), "--out", "cache/replay"]), 0)
        self.assertEqual((first / "manifest.json").read_bytes(), Path("cache/replay/manifest.json").read_bytes())
        self.assertEqual(json.loads(Path("cache/replay/changed.json").read_bytes()), [])
        self.get.assert_not_called()

    def test_data_pack_zip_can_reach_generation_from_a_locked_index(self):
        self.pack(file(self.old, path="world/datapacks/test.zip", server="optional"))
        self.jar.rename("local/test.zip")
        out = self.run_pack("new", "--include-optional")
        entries = port_suite.inputs([out / "manifest.json"])
        (_, pair), = port_suite.analyze(entries)
        self.assertIn("sample/recipe/sticks.json", pair[1].data)

    def test_pack_plan_preserves_sha512_pins_and_only_analyzes_updates(self):
        self.pack(file(self.old))
        lock = self.run_pack("old") / "intake.lock.json"
        self.jar.write_bytes(self.new)
        self.pack(file(self.new, version="2"))
        out = self.run_pack("update", "--against", str(lock), "--plan")
        index = json.loads((out / "plan.json").read_bytes())
        row, = index["releases"]
        self.assertEqual(row["sha256"], hashlib.sha256(self.new).hexdigest())
        self.assertEqual(row["previous_sha256"], hashlib.sha256(self.old).hexdigest())
        self.assertEqual(row["impact"]["handlers"], 0)
        self.assertFalse(index["incomplete"])
        plan = json.loads((out / row["plan"]).read_bytes())
        self.assertEqual(plan["releases"][0]["previous_sha256"], row["previous_sha256"])
        self.assertFalse(Path("mods").exists())
        self.get.assert_not_called()

    def test_reject_unsafe_ambiguous_and_corrupt_inputs_before_publishing_a_manifest(self):
        record = file(self.old)
        for files in [
            [record, record],
            [record, dict(record, path="mods/other.jar")],
            [dict(record, path="mods/../test.jar")],
            [dict(record, fileSize=True)],
            [dict(record, hashes=dict(sha512="e" * 128))],
            [dict(record, downloads=["https://cdn.modrinth.com/data/Ab/versions/1/%2e%2e%2fx.jar"])],
        ]:
            self.pack(*files)
            self.assertFalse(self.run_pack("unsafe", status=1).exists())
        self.assertEqual(intake.main(["--mrpack", "pack.mrpack", "--out", "unrelated"]), 1)
        self.assertFalse(Path("unrelated").exists())
        self.get.assert_not_called()

    def test_bulk_metadata_matches_by_id_and_notes_dependencies(self):
        def release(version, project, requires):
            f = file(self.old, version=version, project=project)
            return dict(id=version, project_id=project, loaders=["fabric"], game_versions=["26.3"],
                        files=[dict(primary=True, filename="test.jar", hashes=f["hashes"],
                                    size=f["fileSize"], url=f["downloads"][0])], dependencies=requires)

        deps = [dict(project_id="B", version_id="older", dependency_type="required"),
                dict(project_id="C", version_id=None, dependency_type="optional")]
        versions = [release("v2", "B", []), release("v1", "A", deps)]
        projects = [dict(id=p, slug=p.lower(), license={"id": "MIT"}) for p in ["A", "B"]]
        self.get.side_effect = [json.dumps(data).encode() for data in (versions, projects)]
        self.assertEqual(intake.main(["v1", "v2", "--jars", "local", "--out", "cache/one"]), 0)
        document = json.loads(Path("cache/one/intake.lock.json").read_bytes())
        self.assertEqual([r["project"] for r in document["releases"]], ["A", "B"])
        self.assertEqual(document["missing_dependencies"], [dict(source="A", project="B", version="older")])
        self.assertEqual(self.get.call_count, 2)

    def local_jar(self, filename, fabric=None, members=None):
        path = Path("incoming", filename)
        path.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            if fabric is not None:
                archive.writestr("fabric.mod.json", json.dumps(dict(schemaVersion=1, version="1", **fabric)))
            for name, data in (members or {}).items():
                archive.writestr(name, data)
        return path

    def local(self, name, *extra, status=0):
        out = Path("cache", name)
        result = intake.main(["--local", "incoming", "--out", str(out), *extra])
        self.assertEqual(result, status, self.output.getvalue())
        self.get.assert_not_called()
        return out, json.loads((out / "work.json").read_bytes())

    def read_pack(self, out, *args):
        import mmc_port

        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            self.assertEqual(mmc_port.main(["pack", str(out), *args]), 0, self.output.getvalue())
        return json.loads(output.getvalue())

    def test_declared_bundles_explain_repeated_needs_without_admitting_nested_or_client_providers(self):
        provider = self.local_jar("lib.jar", dict(id="library", environment="client", provides=["alias"]))
        nested = provider.read_bytes()
        provider.unlink()
        self.local_jar("pack.jar", dict(id="pack", jars=[{"file": "inner.jar"}, {"file": "bad.jar"}]),
                       {"inner.jar": nested, "undeclared.jar": nested, "bad.jar": b"invalid"})
        for name in ("first", "second"):
            self.local_jar(name + ".jar", dict(id=name, depends={"alias": "*"}))
        self.local_jar("forge.jar", members={"META-INF/mods.toml": """
            [[mods]]
            modId = "forge_only"
            [[dependencies.forge_only]]
            modId = "alias"
            mandatory = true
        """})
        out, data = self.local("bundle")
        self.assertEqual(len(data["missing_dependencies"]), 3)
        self.assertTrue(all(not row["after"] for row in data["releases"]))
        for path in Path("incoming").glob("*.jar"):
            path.unlink()
        fabric, forge = self.read_pack(out, "alias", "--view", "dependencies")["rows"]
        self.assertEqual((fabric["consumers"], fabric["bundled_count"], forge["bundled_count"]), (2, 1, 0))
        lead, = fabric["bundled"]
        self.assertEqual((lead["port"], lead["member"], lead["environment"]), ("mods/pack", "inner.jar", "client"))
        review, = self.read_pack(out, "--view", "review")["rows"]
        self.assertIn("bad.jar", review["bundle_issues"][0])

    def test_jarjar_leads_use_declared_paths_and_matching_loader_descriptors_only(self):
        path = "META-INF/jars/nested.jar"
        nested = self.local_jar("nested.jar", members={"META-INF/neoforge.mods.toml": '[[mods]]\nmodId="helper"'})
        self.local_jar("outer.jar", members={
            "META-INF/neoforge.mods.toml": '[[mods]]\nmodId="demo"\n[[dependencies.demo]]\nmodId="helper"',
            "META-INF/jarjar/metadata.json": json.dumps(dict(jars=[dict(path=path)])),
            path: nested.read_bytes()})
        nested.unlink()
        out, data = self.local("jarjar")
        self.assertEqual(len(data["releases"]), 1)
        need, = self.read_pack(out, "--view", "dependencies")["rows"]
        self.assertEqual((need["category"], need["name"]), ("neoforge", "helper"))
        lead, = need["bundled"]
        self.assertEqual(lead["member"], path)
        self.assertTrue(lead["consumer"])

    def test_local_loader_order_aliases_and_nested_client_payload(self):
        self.local_jar("a.JAR", dict(id="addon", depends={"alias": [">=1", "2"], "minecraft": "*"},
                                     recommends={"optional": "*"}))
        self.local_jar("z.jar", dict(id="provider", provides=["alias"], environment="client"),
                       {"META-INF/jars/nested.jar": self.old})
        self.local_jar("forge.jar", members={"META-INF/mods.toml": """
            [[mods]]
            modId = "forge_only"
            [[dependencies.forge_only]]
            modId = "dependency"
            mandatory = true
            [[dependencies.forge_only]]
            modId = "ignored"
            mandatory = false
        """})
        self.local_jar("multi.jar", dict(id="fabric_part"), {"META-INF/neoforge.mods.toml": """
            [[mods]]
            modId = "neo_part"
            [[dependencies.neo_part]]
            modId = "forge_only"
            type = "required"
            [[dependencies.neo_part]]
            modId = "graphics"
            type = "required"
            side = "CLIENT"
            [[dependencies.neo_part]]
            modId = "conflicting"
            type = "incompatible"
        """})
        out, report = self.local("first")
        rows = {row["filename"]: row for row in report["releases"]}
        self.assertEqual(rows["z.jar"]["loaders"]["fabric"]["environment"], "client")
        self.assertEqual(rows["z.jar"]["nested"], 1)
        self.assertEqual(rows["a.JAR"]["after"], [rows["z.jar"]["sha256"]])
        self.assertEqual(rows["multi.jar"]["loaders"]["neoforge"]["client_required"], ["graphics"])
        self.assertEqual(rows["multi.jar"]["mods"], ["fabric_part", "neo_part"])
        self.assertTrue(rows["multi.jar"]["port"].startswith("mods/local-"))
        self.assertEqual({(d["id"], d["reason"]) for d in report["missing_dependencies"]},
                         {("dependency", "not in set"), ("forge_only", "other loader")})
        entries = port_suite.inputs([out / "manifest.json"])
        self.assertEqual(len(entries), 4)
        ports = [e["port"] for e in entries]
        self.assertLess(ports.index("mods/provider"), ports.index("mods/addon"))
        scan = port_suite.port_batch.scan(entries, set(), allow_new=True)
        self.assertEqual([r["sha256"] for r in scan["releases"]], [r["sha256"] for r in report["releases"]])
        self.assertFalse(Path("META-INF").exists())

    def test_conflicting_builds_are_separate_from_exact_duplicates(self):
        first = self.local_jar("old.jar", dict(id="example"))
        self.local_jar("other.jar", dict(id="example"), {"other": "another build"})
        self.local_jar("dependent.jar", dict(id="consumer", depends={"example": "*"}))
        out, report = self.local("ambiguous", "--local", str(first))
        self.assertEqual(len(report["duplicates"]), 1)
        self.assertEqual(len(report["conflicts"]["example"]), 2)
        self.assertEqual(report["missing_dependencies"][0]["reason"], "ambiguous")
        self.assertEqual([e["port"] for e in port_suite.inputs([out / "manifest.json"])], ["mods/consumer"])
        choices = [port_suite.inputs([out / part]) for part in report["alternatives"]]
        self.assertEqual([len(group) for group in choices], [1, 1])
        self.assertEqual({Path(group[0]["jar"]).stem for group in choices}, set(report["conflicts"]["example"]))

    def test_local_bad_archives_and_descriptors_do_not_hide_a_valid_neighbor(self):
        self.local_jar("valid.jar", dict(id="valid"))
        self.local_jar("missing.jar", members={"other": "no mod ID"})
        self.local_jar("traversal.jar", dict(id="bad"), {"../bad": "no"})
        self.local_jar("data.jar", dict(id="bad"), {"data/example/invalid.json": "{}"})
        self.local_jar("lang.jar", dict(id="bad"), {"assets/example/lang/en_us.json": "{ // comment"})
        self.local_jar("huge.jar", members={"fabric.mod.json": b" " * ((1 << 20) + 1)})
        self.local_jar("duplicate.jar", members={"fabric.mod.json": '{"id":"one","id":"two"}'})
        self.local_jar("bad-deps.jar", dict(id="bad", depends={"demo": True}))
        self.local_jar("toml.jar", members={"META-INF/mods.toml": '[[mods]]\nmodId = "../../file"'})
        Path("incoming/broken.jar").write_bytes(b"invalid")
        with zipfile.ZipFile("incoming/crc.jar", "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"crc"}')
            archive.writestr("payload", "intact")
        path = Path("incoming/crc.jar")
        path.write_bytes(path.read_bytes().replace(b"intact", b"broken"))
        out, report = self.local("mixed")
        self.assertEqual(len(report["rejected"]), 10)
        self.assertTrue(all(r["reason"] for r in report["rejected"]))
        self.assertEqual(len(list(Path("cache/port-jars/local").glob("*.jar"))), 1)
        self.assertEqual([e["port"] for e in port_suite.inputs([out / "changed.json"])], ["mods/valid"])
        self.assertEqual(intake.main(["--local", "incoming", "--fetch", "--out", "cache/network"]), 1)
        self.get.assert_not_called()

    def test_local_preserves_reviewed_sibling_names_without_guessing_reused_names(self):
        provider = self.local_jar("base-1.jar", dict(id="base"))
        self.local_jar("addon.jar", dict(id="addon"))
        out, _ = self.local("together")
        paths = {e["port"]: Path(e["jar"]) for e in port_suite.inputs([out / "manifest.json"])}
        sibling = paths["mods/addon"].with_name(provider.name)
        self.assertTrue(sibling.samefile(paths["mods/base"]))
        other = self.local_jar("other/base-1.jar", dict(id="unrelated"))
        changed, _ = self.local("different", "--local", str(other))
        for entry in port_suite.inputs([changed / "manifest.json"]):
            self.assertFalse(Path(entry["jar"]).with_name(provider.name).exists())
        self.assertEqual(sibling.read_bytes(), provider.read_bytes())

    def test_local_update_keeps_baseline_and_current_sibling_pins_separate(self):
        provider = self.local_jar("base.jar", dict(id="base"))
        self.local_jar("addon.jar", dict(id="addon"))
        old = provider.read_bytes()
        output, _ = self.local("prior")
        self.local_jar("base.jar", dict(id="base"), {"test": b"after"})
        self.local_jar("addon.jar", dict(id="addon"), {"test": b"after"})
        fresh, _ = self.local("updated", "--against", str(output / "intake.lock.json"))
        items = json.loads((fresh / "changed.json").read_bytes())
        addon, = [entry for entry in items if entry["port"] == "mods/addon"]
        self.assertEqual(Path(addon["against"]).with_name("base.jar").read_bytes(), old)
        self.assertEqual(Path(addon["jar"]).with_name("base.jar").read_bytes(), provider.read_bytes())
        self.assertNotEqual(old, provider.read_bytes())

    def test_local_snapshots_replay_pair_changes_and_refuse_tampered_pins(self):
        changing = self.local_jar("same.jar", dict(id="changing"), {"value": b"before"})
        original = changing.read_bytes()
        self.local_jar("stable.jar", dict(id="stable"))
        removed = self.local_jar("gone.jar", dict(id="gone"))
        before, _ = self.local("before")
        lock = before / "intake.lock.json"
        removed.unlink()
        self.local_jar("same.jar", dict(id="changing"), {"value": b"after"})
        self.local_jar("new.jar", dict(id="fresh"))
        after, report = self.local("after", "--against", str(lock))
        pairs = {e["port"]: e for e in port_suite.inputs([after / "changed.json"])}
        self.assertEqual(set(pairs), {"mods/changing", "mods/fresh"})
        self.assertNotIn("against", pairs["mods/fresh"])
        pair = pairs["mods/changing"]
        self.assertEqual(Path(pair["against"]).read_bytes(), original)
        self.assertEqual(Path(pair["jar"]).read_bytes(), changing.read_bytes())
        self.assertEqual(len(report["removed"]), 1)
        self.assertEqual(intake.main(["--locked", str(lock), "--against", str(lock), "--out", "cache/replay"]), 0)
        self.assertEqual((before / "manifest.json").read_bytes(), Path("cache/replay/manifest.json").read_bytes())
        self.assertEqual(json.loads(Path("cache/replay/work.json").read_bytes())["batches"], [])
        Path(pair["against"]).write_bytes(b"." * len(original))
        self.assertEqual(intake.main(["--locked", str(lock), "--out", "cache/tampered"]), 1)
        self.assertFalse(Path("cache/tampered").exists())
        self.get.assert_not_called()

    def test_local_lock_never_supplies_paths_or_unverified_identity(self):
        self.local_jar("local.jar", dict(id="correct"))
        before, _ = self.local("before")
        lock = before / "intake.lock.json"
        doc = json.loads(lock.read_bytes())
        pin, = doc["releases"]
        invalid = [dict(doc, format=True), dict(doc, releases={}), dict(doc, releases=[pin, pin])]
        for entry in [None, 3, [], {}, dict(pin, size=True), dict(pin, filename="../local.jar"),
                      dict(pin, sha256="../../x"), dict(pin, mods=[[]]), dict(pin, mods=["wrong"]),
                      dict(pin, jar="incoming/local.jar")]:
            invalid.append(dict(doc, releases=[entry]))
        for item in invalid:
            lock.write_text(json.dumps(item), encoding="utf-8")
            with self.subTest(document=item):
                self.assertEqual(intake.main(["--locked", str(lock), "--out", "cache/denied"]), 1)
                self.assertFalse(Path("cache/denied").exists())
        self.get.assert_not_called()

    def test_local_publication_failure_leaves_no_partial_snapshot(self):
        self.local_jar("local.jar", dict(id="example"))
        with patch("os.link", side_effect=OSError("unsupported " + "x" * 1000)):
            _, report = self.local("failed", status=1)
        reason = report["rejected"][0]["reason"]
        self.assertIn("hard link", reason)
        self.assertLessEqual(len(reason), 512)
        self.assertFalse(list(Path("cache/port-jars/local").iterdir()))

    def test_plan_scan_respects_reserved_worker_ceiling_and_preserves_reports(self):
        import port_intake_plan

        for index in range(3):
            mod = f"cap{index}"
            recipe = {"type": "minecraft:crafting_shapeless",
                      "ingredients": ["stick"], "result": {"id": "paper"}}
            self.local_jar(mod + ".jar", dict(id=mod),
                           {f"data/{mod}/recipe/test.json": json.dumps(recipe)})
        out, _ = self.local("capacity")
        entries = port_suite.inputs([out / "manifest.json"])
        batch = port_suite.port_batch
        cap = dict(cpus=8, ram_mib=32768, disk_mib=32768)
        with (patch.object(batch.port_capacity, "snapshot", return_value=cap),
              patch.object(batch.port_capacity, "_slots",
                           side_effect=lambda wanted, cpus: contextlib.nullcontext(wanted)),
              patch.object(batch, "ProcessPoolExecutor", wraps=batch.ProcessPoolExecutor) as pool):
            with patch.dict("os.environ", {"MMC_PORT_JOBS": "1"}):
                serial = port_intake_plan.analyze(entries)
            pool.assert_not_called()
            with patch.dict("os.environ", {"MMC_PORT_JOBS": "2"}):
                parallel = port_intake_plan.analyze(entries)
            pool.assert_called_once_with(max_workers=2)
            self.assertEqual(serial, parallel)

            pool.reset_mock()
            report = io.StringIO()
            with (patch.dict("os.environ", {"MMC_PORT_JOBS": "2"}),
                  contextlib.redirect_stdout(report)):
                result = batch.main([str(out / "manifest.json"), "--plan", "--json", "--jobs", "1"])
            self.assertEqual(result, int(bool(serial["drift"])))
            self.assertEqual(json.loads(report.getvalue()), serial)
            pool.assert_not_called()

            paired = [dict(entries[0], against=entries[0]["jar"]), entries[1]]
            with (patch.dict("os.environ", {"MMC_PORT_JOBS": "2"}),
                  patch.object(batch.port_capacity, "batch_workers",
                               wraps=batch.port_capacity.batch_workers) as workers):
                compared = port_intake_plan.analyze(paired)
            self.assertEqual(workers.call_args.args[1:3], (1, "scan"))
            self.assertEqual(compared["releases"][0]["previous_sha256"],
                             compared["releases"][0]["sha256"])
            pool.assert_not_called()
        self.get.assert_not_called()

    def test_pack_plan_excludes_collisions_and_preserves_failed_group_evidence(self):
        for mod in ("ok", "broken", "next", "either", "also"):
            self.local_jar(mod + ".jar", dict(id="choice" if mod in {"either", "also"} else mod),
                           {"label": mod})
        self.local_jar("repeat.jar", dict(id="ok"), {"label": "new variant"})
        original = port_suite.port_batch.plan_report

        def plan(entries, allowed):
            if any(e["port"] == "mods/broken" for e in entries):
                raise ValueError("refused class")
            return original(entries, allowed)

        with patch.object(port_suite.port_batch, "plan_report", side_effect=plan):
            out, report = self.local("separate", "--plan", status=1)
        index = json.loads((out / "plan.json").read_bytes())
        self.assertEqual(index["counts"]["failed"], 1)
        self.assertEqual(index["intake_review"]["alternatives"], 4)
        self.assertTrue(index["incomplete"])
        self.assertEqual(index["failures"][0]["ports"], ["mods/broken"])
        self.assertEqual(index["splits"][0]["reason"], "refused class")
        survivor, = index["releases"]
        self.assertEqual(survivor["port"], "mods/next")
        self.assertTrue(survivor["reduced"])
        self.assertTrue(json.loads((out / survivor["plan"]).read_bytes())["incomplete_peer_set"])
        self.assertEqual(len(report["batches"]), 1)
        self.assertFalse(Path("mods").exists())

    def test_plan_refuses_a_different_baseline_and_skips_unchanged_lock(self):
        self.local_jar("mod.jar", dict(id="demo"))
        before, _ = self.local("before")
        lock = str(before / "intake.lock.json")
        self.local_jar("mod.jar", dict(id="demo"), {"label": "new"})
        original = port_suite.port_batch.plan_report

        def altered(entries, allowed):
            report = original(entries, allowed)
            report["releases"][0]["previous_sha256"] = None
            return report

        with patch.object(port_suite.port_batch, "plan_report", side_effect=altered):
            out, _ = self.local("changed", "--against", lock, "--plan", status=1)
        index = json.loads((out / "plan.json").read_bytes())
        self.assertIn("baseline", index["failures"][0]["reason"])
        self.assertFalse(index["releases"])
        self.assertFalse((out / "plans").exists())
        with patch.object(port_suite.port_batch, "plan_report", side_effect=AssertionError("unchanged")):
            self.assertEqual(intake.main(["--locked", lock, "--against", lock, "--plan", "--out", "cache/same"]), 0)
        self.assertEqual(json.loads(Path("cache/same/plan.json").read_bytes())["counts"]["planned"], 0)

    def test_pack_reader_ranks_shared_targets_across_batches_and_bounds_advisory_results(self):
        import port_intake_plan

        for i in range(8):
            self.local_jar(f"mod{i}.jar", dict(id=f"mod{i}"))
        original = port_suite.port_batch.plan_report

        def plan(entries, allowed):
            report = original(entries, allowed)
            report["hooks"]["unmapped"] = [dict(target="demo/Server.tick", kind="event",
                                                  ports={e["port"]: 2 for e in entries})]
            return report

        with patch.object(port_suite.port_batch, "plan_report", side_effect=plan), patch("port_intake_local.MAX_BATCH", 4):
            out, _ = self.local("queue", "--plan")
        with patch.object(port_intake_plan, "analyze", side_effect=AssertionError("unexpected rescan")):
            shared, = self.read_pack(out, "server.tick", "--view", "shared")["rows"]
            self.assertEqual((shared["port_count"], shared["omitted_ports"]), (8, 3))
            self.assertEqual(self.read_pack(out, "mod7")["rows"][0]["plan"], "plans/0002.json")
            self.assertEqual(self.read_pack(out, "--limit", "2", "--offset", "2")["next_offset"], 4)
            self.assertEqual(self.read_pack(out, "--view", "updates")["matches"], 0)

    def test_overlapping_multi_id_alternatives_and_native_aliases_never_share_a_batch(self):
        self.local_jar("base.jar", dict(id="shared"))
        self.local_jar("multi.jar", dict(id="shared"), {"META-INF/mods.toml": '[[mods]]\nmodId = "different"'})
        self.local_jar("one.jar", dict(id="one_mod"))
        self.local_jar("two.jar", dict(id="one-mod"))
        _, report = self.local("split")
        self.assertEqual(len(report["shared_libraries"]["one_mod"]), 2)
        self.assertEqual(len(report["batches"]), 2)
        self.assertEqual(len(report["alternatives"]), 2)

    def test_batch_boundaries_shared_crate_and_cycles(self):
        limit = port_suite.port_native.MAX_BATCH
        for number in range(2 * limit + 1):
            self.local_jar(f"file-{number}.jar", dict(id=f"base_{number}"))
        for name in ("explorerscompass", "naturescompass"):
            self.local_jar(name + ".jar", dict(id=name))
        self.local_jar("one.jar", dict(id="a", depends={"b": "*"}))
        self.local_jar("two.jar", dict(id="b", depends={"a": "*"}))
        self.local_jar("three.jar", dict(id="blocked", depends={"a": "*"}))
        out, report = self.local("large")
        self.assertEqual(len(report["cycle_or_blocked"]), 3)
        batches = [port_suite.inputs([out / f]) for f in report["batches"]]
        self.assertEqual([e for group in batches for e in group], port_suite.inputs([out / "changed.json"]))
        self.assertTrue(all(1 <= len(group) <= limit for group in batches))
        self.assertEqual(sum(e["port"] == "mods/compasses" for group in batches for e in group), 2)
        self.assertTrue(all(len({e["port"] for e in group}) == len(group) for group in batches))
