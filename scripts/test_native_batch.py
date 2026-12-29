"""Native batch regressions; fixture repository and transcript server are disposable, not game evidence."""
import copy
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import native_batch as batch
from port_test_fixture import executable_stub


class NativeBatchTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.repo = Path(self.temp.name) / "repo"
        self.repo.mkdir()
        def write(path, data):
            p = self.repo / path
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(data, encoding="utf-8")
            return p
        self.write = write
        self.git = lambda *args: subprocess.check_output(["git", "-C", str(self.repo), *args])
        self.git("init", "-q")
        write(batch.RUNNER, (batch.ROOT / batch.RUNNER).read_text(encoding="utf-8"))
        self.before = "mods target/mods/sample.mmc\nconfig-file ../fixtures/batch.conf game.conf\nstart\nsteps check\nstop\n"
        for name in ("good", "bad"):
            write(f"tests/scenarios/{name}.txt", self.before if name == "good" else self.before.replace("steps check", "expect NEVER-SEEN"))
        write("tests/fixtures/batch.conf", "original\n")
        write("tests/fixtures/scenario-steps/check.txt", "expect moddedmc: loaded sample\n")
        self.git("add", "scripts", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "fixture")
        self.rev = self.git("rev-parse", "HEAD").decode().strip()
        binfile = Path(sys.executable).resolve()
        pin = {"path": str(binfile), "sha256": batch.sha(binfile)}
        self.mods = Path(self.temp.name) / "mods"
        self.mods.mkdir()
        (self.mods / "sample.mmc").write_bytes(b"sample")
        self.plan = dict(version=1, revision=self.rev, pwsh_sha256=batch.sha(Path(shutil.which("pwsh") or sys.executable)),
                         server=pin, bot=pin, mods_directory=str(self.mods),
                         packages={"sample.mmc": hashlib.sha256(b"sample").hexdigest()}, asset_jars=[],
                         cases=[dict(name="good", seed=4, port=29600), dict(name="bad", seed=4, port=29610)])

    def test_named_screen_upload_freezes_exact_text_fixture_and_digest(self):
        data = bytes.fromhex("1f8b010203")
        digest = hashlib.sha256(data).hexdigest()
        path = "tests/fixtures/create-cannon/paid.nbt.hex"
        scenario = "mods target/mods/sample.mmc\nstart frozen\nbotstart owner\n" + (
            f"bot screen-upload {path} {digest}\nstop\n")
        self.write(batch.FAST_RUNNER, (batch.ROOT / batch.FAST_RUNNER).read_text(encoding="utf-8"))
        self.write(path, data.hex() + "\n")
        self.write("tests/scenarios/good.txt", scenario)
        self.git("add", "scripts", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example",
                 "commit", "-qm", "named screen upload")
        rev = self.git("rev-parse", "HEAD").decode().strip()
        # The exact tracked text fixture is retained, not inferred/omitted.
        staged = self.repo / "screen-upload"
        batch.freeze(self.repo, rev, staged, [self.plan["cases"][0]], self.plan["packages"],
                     runner=batch.FAST_RUNNER)
        self.assertEqual((staged / path).read_text(encoding="ascii"), data.hex() + "\n")
        import port_context
        bot_source = "engine/moddedmc-bot/src/main.rs"
        self.write(bot_source, (batch.ROOT / bot_source).read_text(encoding="utf-8"))
        with patch.object(port_context, "ROOT", self.repo.resolve()):
            port_context.native_inputs("good", self.plan["packages"], fast=True)
        self.write(path, "1f8b0102\n")
        self.git("add", path)
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example",
                 "commit", "-qm", "wrong named upload digest")
        bad = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            batch.freeze(self.repo, bad, None, [self.plan["cases"][0]], self.plan["packages"],
                         runner=batch.FAST_RUNNER)
        (self.repo / path).write_bytes(b"\xef\xbb\xbf" + data.hex().encode("ascii") + b"\n")
        with patch.object(port_context, "ROOT", self.repo.resolve()), self.assertRaises(UnicodeDecodeError):
            port_context.native_inputs("good", self.plan["packages"], fast=True)
        self.git("add", path)
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example",
                 "commit", "-qm", "BOM named upload fixture")
        bom = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaises(UnicodeDecodeError):
            batch.freeze(self.repo, bom, None, [self.plan["cases"][0]], self.plan["packages"],
                         runner=batch.FAST_RUNNER)

    def test_importer_native_profile(self):
        plan = dict(self.plan, version=2, profile="importer")
        batch.validate(plan)
        with self.assertRaisesRegex(ValueError, "importer default seed"):
            batch.freeze(self.repo, self.rev, self.repo / "wrong-default", plan["cases"], plan["packages"], "importer")
        with self.assertRaises(ValueError):
            batch.validate(dict(plan, profile="custom"))
        with self.assertRaises(ValueError):
            batch.validate(dict(self.plan, profile="importer"))

    def test_freeze_only_exact_tracked_closure(self):
        self.write("tests/fixtures/batch.conf", "dirty unrelated checkout")
        self.write("tests/fixtures/scenario-steps/check.txt", "reject unexpected mutable text")
        snap = self.repo / "ignored"
        blobs = batch.freeze(self.repo, self.rev, snap, self.plan["cases"], self.plan["packages"])
        self.assertEqual(len(blobs), 5)
        self.assertEqual((snap / "tests/fixtures/batch.conf").read_text(), "original\n")
        self.assertIn("loaded sample", (snap / "tests/fixtures/scenario-steps/check.txt").read_text())
        self.assertFalse((snap / ".git").exists())
        self.assertFalse((snap / "target").exists())

    def test_reject_before_any_launch(self):
        for field, value in (("port", 29601), ("name", "good"), ("name", "../bad")):
            plan = copy.deepcopy(self.plan)
            plan["cases"][1][field] = value
            with self.assertRaises(ValueError):
                batch.validate(plan)
        with self.assertRaisesRegex(ValueError, "PowerShell not found"):
            batch.run(self.plan, self.repo, "intentionally-missing-native-batch-pwsh", 2, False)
        plan = copy.deepcopy(self.plan)
        plan["packages"]["sample.mmc"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "input hash mismatch"):
            batch.inputs(plan)
        self.assertFalse((self.repo / "run").exists())

    def test_batch_reads_exact_blobs_across_chunks_and_duplicate_contents(self):
        cases = []
        for i in range(66):
            name = f"fixture-{i}"
            self.write(f"tests/scenarios/{name}.txt", f"# {i % 4}\n" + self.before)
            cases.append(dict(name=name, seed=12345))
        self.git("add", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "matrix")
        rev = self.git("rev-parse", "HEAD").decode().strip()
        folder = self.repo / "snapshot"
        blobs = batch.freeze(self.repo, rev, folder, cases, self.plan["packages"])
        self.assertEqual(len(blobs), len(cases) + 3)
        for name, oid in blobs.items():
            data = (folder / name).read_bytes()
            self.assertEqual(hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest(), oid)
        for case in cases:
            path = Path(f"tests/scenarios/{case['name']}.txt")
            self.assertEqual((folder / path).read_text(), (self.repo / path).read_text())

    def test_missing_config_and_datapack_refused(self):
        for n, line, reason in (("missing", "config-file ../fixtures/missing.conf x", "missing"),
                                ("outside", "config-file ../../.git/config x", "unreviewed"),
                                ("pack", "datapack tests/somepack p", "datapack")):
            self.write(f"tests/scenarios/{n}.txt", line + "\nstart\nstop\n")
            self.git("add", "tests")
            self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", n)
            rev = self.git("rev-parse", "HEAD").decode().strip()
            with self.assertRaisesRegex(ValueError, reason):
                batch.freeze(self.repo, rev, self.repo / ("out-" + n), [{"name": n}], self.plan["packages"])

    def test_v3_datapacks_freeze_only_tracked_initial_json_closure(self):
        import fast_scenario
        self.write(batch.FAST_RUNNER, (batch.ROOT / batch.FAST_RUNNER).read_text(encoding="utf-8"))
        source = "tests/fixtures/paid-datapack"
        meta = self.write(source + "/pack.mcmeta", '{"pack":{"description":"fixture"}}')
        member = self.write(source + "/data/example/recipe/paid.json", '{"old":true}')
        header = "mods target/mods/sample.mmc\n"
        valid = header + f"datapack {source} paid\nstart\nstop\nstart\nstop\n"
        self.write("tests/scenarios/pack-valid.txt", valid)
        for name, body in (("late", header + f"start\nstop\ndatapack {source} paid\nstart\nstop\n"),
                           ("duplicate", valid.replace("start", f"datapack {source} paid\nstart", 1)),
                           ("escape", valid.replace(source, "tests/fixtures/../escape")),
                           ("unsafe-dest", valid.replace(" paid\n", " ../paid\n")),
                           ("device-dest", valid.replace(" paid\n", " con\n")),
                           ("device-source", valid.replace(source, "tests/fixtures/nul")),
                           ("missing", valid.replace(source, "tests/fixtures/missing")),
                           ("helper", header + "start\nsteps pack-helper\nstop\n")):
            self.write(f"tests/scenarios/pack-{name}.txt", body)
        self.write("tests/fixtures/scenario-steps/pack-helper.txt", f"datapack {source} paid\n")
        self.git("add", "scripts", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "pack inputs")
        rev = self.git("rev-parse", "HEAD").decode().strip()
        member.write_text('{"dirty":true}')
        self.write(source + "/data/example/recipe/untracked.json", '{}')
        snap = self.repo / "pack-snapshot"
        case = [dict(name="pack-valid", seed=12345)]
        blobs = batch.freeze(self.repo, rev, snap, case, self.plan["packages"], "importer",
                             runner=batch.FAST_RUNNER)
        self.assertEqual((snap / member.relative_to(self.repo)).read_text(), '{"old":true}')
        self.assertEqual((snap / meta.relative_to(self.repo)).read_text(), '{"pack":{"description":"fixture"}}')
        self.assertEqual(len([p for p in blobs if p.startswith(source + "/")]), 2)
        with patch.object(fast_scenario, "ROOT", snap):
            parsed, _ = fast_scenario.read_strict_scenario(snap / "tests/scenarios/pack-valid.txt")
            self.assertEqual(parsed.count("start"), 2)
            self.assertEqual(parsed.count(f"datapack {source} paid"), 1)
        with self.assertRaisesRegex(ValueError, "datapack"):
            batch.freeze(self.repo, rev, None, case, self.plan["packages"])
        for name in ("late", "duplicate", "escape", "unsafe-dest", "device-dest", "device-source", "missing", "helper"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                batch.freeze(self.repo, rev, None, [dict(name="pack-" + name)], self.plan["packages"],
                             "importer", runner=batch.FAST_RUNNER)
            with self.subTest(strict=name), patch.object(fast_scenario, "ROOT", self.repo), self.assertRaises(ValueError):
                fast_scenario.read_strict_scenario(self.repo / f"tests/scenarios/pack-{name}.txt")

        # An ordinary directory may contain binary/other formats; v3 does not silently omit them.
        extra = self.write(source + "/other.txt", "extra")
        self.git("add", str(extra.relative_to(self.repo)))
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "other member")
        bad_rev = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(ValueError, "nonportable datapack member"):
            batch.freeze(self.repo, bad_rev, None, case, self.plan["packages"], "importer", runner=batch.FAST_RUNNER)
        with patch.object(fast_scenario, "ROOT", self.repo), self.assertRaises(fast_scenario.OtherProfile):
            fast_scenario.read_strict_scenario(self.repo / "tests/scenarios/pack-valid.txt")

        # Exact tracked bytes, not just a file extension or absence of NUL, must decode.
        self.git("rm", str(extra.relative_to(self.repo)))
        invalid = self.write(source + "/data/example/recipe/invalid.json", "")
        invalid.write_bytes(b"\xff")
        self.git("add", str(invalid.relative_to(self.repo)))
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "non UTF-8 member")
        invalid_rev = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaises(UnicodeDecodeError):
            batch.freeze(self.repo, invalid_rev, None, case, self.plan["packages"], "importer", runner=batch.FAST_RUNNER)
        with patch.object(fast_scenario, "ROOT", self.repo), self.assertRaises(UnicodeDecodeError):
            fast_scenario.read_strict_scenario(self.repo / "tests/scenarios/pack-valid.txt")

        # Git mode, not the local checkout or a link target, is authoritative.
        self.git("rm", str(invalid.relative_to(self.repo)))
        oid = self.git("hash-object", "-w", str(member.relative_to(self.repo))).decode().strip()
        self.git("update-index", "--add", "--cacheinfo", f"120000,{oid},{source}/data/example/linked.json")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "link member")
        link_rev = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(ValueError, "not a regular tracked datapack file"):
            batch.freeze(self.repo, link_rev, None, case, self.plan["packages"], "importer", runner=batch.FAST_RUNNER)

    def test_v3_datapack_preview_rejects_reserved_and_wide_implicit_parents_before_staging(self):
        source = "tests/fixtures/paid-datapack"
        scenario = ["mods target/mods/sample.mmc", f"datapack {source} paid", "start", "stop"]
        for members, reason in (([source + "/pack.mcmeta", source + "/data/example/con.json"],
                                 "nonportable datapack member"),
                                ([source + "/pack.mcmeta"] + [
                                    source + f"/data/example/branch-{i}/nested/paid.json" for i in range(255)],
                                 "portable member count")):
            stage = []
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                batch.inspect_inputs([dict(name="paid")], self.plan["packages"], lambda _: scenario,
                                     lambda *paths: stage.extend(paths), profile="importer", infer_seeds=True,
                                     datapack_members=lambda _: members)
            self.assertFalse(stage)

    def test_config_readiness_freezes_declared_sources_before_play(self):
        mods = "mods target/mods/sample.mmc\n"
        initial = "config-file ../fixtures/batch.conf nested/game.conf\n"
        update = "config-update ../fixtures/update.conf nested/game.conf\n"
        self.write("tests/fixtures/update.conf", "updated\n")
        valid = initial + "start\n" + update + "stop\nstart\nstop\n"
        scenarios = {
            "late": ("start\n" + initial + "stop\n", "late config-file"),
            "late-after-stop": ("start\nstop\n" + initial + "start\nstop\n", "late config-file"),
            "early-update": (initial + update + "start\nstop\n", "outside a declared live boot"),
            "stopped": (initial + "start\nstop\n" + update, "outside a declared live boot"),
            "crashed": (initial + "start-crash host_after_transfer_commit\nawait-crash\n" + update,
                        "outside a declared live boot"),
            "undeclared": ("start\n" + update + "stop\n", "unexpected config staging"),
            "alias": (initial + "start\n" + update.replace("nested/game.conf", "nested/Game.conf") + "stop\n",
                      "nonportable config-update"),
            "prefix": (initial + initial.replace("nested/game.conf", "nested") + "start\nstop\n",
                       "config path conflicts"),
            "duplicate": (initial + initial.replace("nested/game.conf", "nested/Game.conf") + "start\nstop\n",
                          "unexpected config staging"),
            "too-many": ("".join(initial.replace("game.conf", f"{i}.conf") for i in range(17))
                         + "start\nstop\n", "too many config files"),
        }
        self.write("tests/scenarios/config-valid.txt", mods + valid)
        for name, (scenario, _) in scenarios.items():
            self.write(f"tests/scenarios/config-{name}.txt", mods + scenario)
        self.git("add", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "config cases")
        rev = self.git("rev-parse", "HEAD").decode().strip()
        self.write("tests/fixtures/batch.conf", "mutable initial\n")
        self.write("tests/fixtures/update.conf", "mutable update\n")
        snap = self.repo / "config-valid"
        rows = [{"name": "config-valid", "seed": 12345}]
        result = batch.freeze(self.repo, rev, snap, rows, self.plan["packages"], "importer")
        for path, expected in (("tests/fixtures/batch.conf", b"original\n"),
                               ("tests/fixtures/update.conf", b"updated\n")):
            self.assertEqual(result[path], self.git("rev-parse", f"{rev}:{path}").decode().strip())
            self.assertEqual((snap / path).read_bytes(), expected)
        for name, (_, reason) in scenarios.items():
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                batch.freeze(self.repo, rev, self.repo / f"config-{name}",
                             [{"name": f"config-{name}", "seed": 12345}], self.plan["packages"], "importer")

    def test_extra_kit_and_late_mods_refused(self):
        with self.assertRaisesRegex(ValueError, "declare the exact kit"):
            batch.freeze(self.repo, self.rev, self.repo / "extra", [{"name": "good"}],
                         {**self.plan["packages"], "other.mmc": "0" * 64})
        self.write("tests/scenarios/late.txt", "start\nmods target/mods/sample.mmc\nstop\n")
        self.git("add", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "late")
        rev = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(ValueError, "late mods declaration"):
            batch.freeze(self.repo, rev, self.repo / "late", [{"name": "late"}], self.plan["packages"])

    def test_authored_seed_is_not_overridden(self):
        self.write("tests/scenarios/seeded.txt", "# normal -Seed 20261126\n" + self.before)
        self.git("add", "tests")
        self.git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "seed")
        rev = self.git("rev-parse", "HEAD").decode().strip()
        with self.assertRaisesRegex(ValueError, "plan seed differs"):
            batch.freeze(self.repo, rev, self.repo / "seedbad", [{"name": "seeded", "seed": 123}], self.plan["packages"])
        self.assertEqual(len(batch.freeze(self.repo, rev, self.repo / "seedok",
                                         [{"name": "seeded", "seed": 20261126}], self.plan["packages"])), 4)

    @unittest.skipUnless(os.name == "posix" and shutil.which("pwsh"), "real PowerShell 7 + POSIX required")
    def test_real_runner_one_failure_is_not_a_green_batch(self):
        stub = Path(self.temp.name) / "transcript-server"
        stub.write_text("#!" + sys.executable + "\n" + """
import sys
from pathlib import Path
if Path("config/game.conf").read_bytes() != b"original\\n":
    raise SystemExit("incorrect frozen configuration")
print('INFO moddedmc: loaded sample 1.0 from mods/sample.mmc')
print('INFO moddedmc: loaded 1 mods in 1ms')
print('Started server; took 0s', flush=True)
for line in sys.stdin:
    if line.strip() == 'stop':
        break
""", encoding="utf-8")
        stub.chmod(0o755)
        self.plan["server"] = {"path": str(stub), "sha256": batch.sha(stub)}
        # Both children must use the frozen commit, not these changed sources.
        self.write("tests/scenarios/good.txt", "expect use mutable checkout and fail\n")
        self.write("tests/fixtures/scenario-steps/check.txt", "expect DIRTY\n")
        self.write("tests/fixtures/batch.conf", "mutable config must not reach the server\n")
        # Git would normally discover the enclosing checkout above this ignored run root.
        # Prevent that: explicit asset mode + -NoCache must not require a git working tree.
        ceiling = str(self.repo / "run/native-batches")
        with patch.dict(os.environ, {"GIT_CEILING_DIRECTORIES": ceiling}):
            self.assertEqual(batch.run(self.plan, self.repo, "pwsh", 2, False), 1)
        out, = (self.repo / "run/native-batches").iterdir()
        read = lambda f: json.loads((out / f).read_text())
        self.assertEqual(read("good.result.json")["status"], "passed")
        self.assertEqual(read("bad.result.json")["first"]["step"], "> expect NEVER-SEEN")
        self.assertEqual(read("result.json")["passed"], 1)
        with self.assertRaises(FileExistsError):
            batch.run(self.plan, self.repo, "pwsh", 2, False)
        profile = dict(self.plan, version=2, profile="importer", cases=[dict(self.plan["cases"][0], seed=12345)])
        with patch.dict(os.environ, {"GIT_CEILING_DIRECTORIES": ceiling}):
            self.assertEqual(batch.run(profile, self.repo, "pwsh", 1, True), 0)
        import tomllib
        run = self.repo / "run/native-batches" / hashlib.sha256(json.dumps(
            profile, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        with (run / "snapshot/run/good/pumpkin.toml").open("rb") as stream:
            native = tomllib.load(stream)["networking"]["java"]
        self.assertTrue(native["compression"]["enabled"])
        self.assertEqual(native["simulation_distance"], 4)


if __name__ == "__main__":
    unittest.main()


class NativeBatchFastRunnerTest(unittest.TestCase):
    def test_v3_fast_runner_executes_without_pwsh_and_verifies_boot_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            def write(path, data):
                p = root / path
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(data, encoding="utf-8")
                return p
            git = lambda *args: subprocess.check_output(["git", "-C", str(root), *args])
            git("init", "-q")
            write(batch.FAST_RUNNER, (batch.ROOT / batch.FAST_RUNNER).read_text(encoding="utf-8"))
            scenario = ("mods target/mods/sample.mmc\nconfig-file ../fixtures/batch.conf game.conf\n"
                        "datapack tests/fixtures/paid-datapack paid\n"
                        "start\nsteps check\nexpect moddedmc: loaded 1 mods in\n"
                        "cmd read-pack\nawait 5 ^PACK:tracked-payload$\n"
                        "config-update ../fixtures/batch-next.conf game.conf\n"
                        "cmd read-config\nawait 5 ^CONFIG:changed$\nstop\n")
            write("tests/scenarios/good.txt", scenario)
            write("tests/scenarios/bad.txt", scenario.replace("steps check", "steps wrong"))
            write("tests/fixtures/scenario-steps/wrong.txt", "cmd mismatch\nawait 0.3 NEVER-SEEN\n")
            write("tests/fixtures/batch.conf", "original\n")
            write("tests/fixtures/batch-next.conf", "changed\n")
            write("tests/fixtures/paid-datapack/pack.mcmeta", '{"pack":{"description":"fixture"}}')
            write("tests/fixtures/paid-datapack/data/example/recipe/paid.json", '"tracked-payload"')
            write("tests/fixtures/scenario-steps/check.txt", "expect moddedmc: loaded sample\n")
            git("add", "scripts", "tests")
            git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "fixture")
            rev = git("rev-parse", "HEAD").decode().strip()

            stub = Path(tmp) / "transcript-server"
            stub.write_text("#!" + sys.executable + "\n" + """
import sys
from pathlib import Path
print('INFO moddedmc: loaded sample 1.0 from mods/sample.mmc')
print('INFO moddedmc: loaded 1 mods in 1ms')
print('Started server; took 0s', flush=True)
for line in sys.stdin:
    if line.strip() == 'stop':
        break
    if line.strip() == 'read-config':
        print('CONFIG:' + Path('config/game.conf').read_text().strip(), flush=True)
    if line.strip() == 'read-pack':
        assert Path('world/datapacks/paid/pack.mcmeta').is_file()
        payload = Path('world/datapacks/paid/data/example/recipe/paid.json').read_text().strip('"')
        print('PACK:' + payload, flush=True)
    if line.strip() == 'mismatch':
        print('[bot] error: expected paper 1, got gold_ingot 5')
        for i in range(8):
            print('[bot] sound:', i, flush=True)
""", encoding="utf-8")
            stub = executable_stub(stub)
            mods = Path(tmp) / "mods"
            mods.mkdir()
            (mods / "sample.mmc").write_bytes(b"sample")
            py_exe = Path(sys.executable).resolve()
            plan = {
                "version": 3, "profile": "importer", "revision": rev,
                "python_sha256": batch.sha(py_exe),
                "server": {"path": str(stub), "sha256": batch.sha(stub)},
                "bot": {"path": str(py_exe), "sha256": batch.sha(py_exe)},
                "mods_directory": str(mods),
                "packages": {"sample.mmc": hashlib.sha256(b"sample").hexdigest()},
                "asset_jars": [],
                "cases": [
                    {"name": "good", "seed": 12345, "port": 29700},
                    {"name": "bad", "seed": 12345, "port": 29710},
                ],
            }
            self.assertEqual(batch.run(plan, root, str(py_exe), 2, False), 1)
            out, = (root / "run/native-batches").iterdir()
            self.assertEqual(json.loads((out / "good.result.json").read_text())["status"], "passed")
            self.assertEqual(json.loads((out / "bad.result.json").read_text())["status"], "failed")
            from importer_cohort import native_failures
            cases = [*plan["cases"], {"name": "lost"}]
            failed, lost = native_failures(out, cases)
            self.assertEqual((failed["case"], failed["source"], failed["line"]),
                             ("bad", "tests/fixtures/scenario-steps/wrong.txt", 2))
            self.assertIn("[bot] error: expected paper 1, got gold_ingot 5", failed["replies"])
            self.assertLessEqual(len(failed["replies"]), 3)
            self.assertEqual((lost["case"], lost["status"]), ("lost", "unconfirmed"))
            res = json.loads((out / "result.json").read_text())
            self.assertEqual((res["status"], res["passed"]), ("not_passed", 1))
            log = (out / "good.log").read_text(encoding="utf-8")
            self.assertEqual(log.count("[scenario] strict-boot loaded-mmc-count=1"), 1)
            self.assertEqual(log.count("[scenario] normal-stop exit-code=0"), 1)
            self.assertEqual(log.count("  ok: INFO moddedmc: loaded 1 mods in 1ms"), 2)

            def refused(new_plan, message):
                with self.assertRaisesRegex(ValueError, message):
                    batch.run(new_plan, root, str(py_exe), 1, False)
                ident = hashlib.sha256(json.dumps(new_plan, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
                rejected = root / "run/native-batches" / ident
                self.assertEqual(json.loads((rejected / "result.json").read_text())["status"], "not_started")
                self.assertFalse(list(rejected.glob("*.start.json")))

            # A valid old regex-only self-test cannot admit a new authoritative v3 run.
            write(batch.FAST_RUNNER, "print('bot expect self-test passed')\n"
                  "print('strict fast proof v2 self-test passed')\n")
            git("add", "scripts")
            git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "old runner")
            refused(dict(plan, revision=git("rev-parse", "HEAD").decode().strip(),
                         cases=[plan["cases"][0]]), "lacks strict proof authority")

            # A .NET-only assertion must be refused before any gameplay child is launched.
            write(batch.FAST_RUNNER, (batch.ROOT / batch.FAST_RUNNER).read_text(encoding="utf-8"))
            write("tests/scenarios/good.txt", scenario.replace("steps check", "expect (?<named>dotnet)"))
            git("add", "scripts", "tests")
            git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "unsupported regex")
            refused(dict(plan, revision=git("rev-parse", "HEAD").decode().strip(),
                         cases=[plan["cases"][0]]), "strict fast scenario preflight failed")
