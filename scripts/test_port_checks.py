"""Scope gameplay evidence to source bindings, trusted fixtures and the packages actually run."""

import io
import json
import os
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_actions
import port_batch
import port_check_fixtures
import port_check_steps
import port_checks
import port_motion_checks


def load_tests(loader, tests, pattern):
    # Standard Scripts CI selects test_port_*.py; include the real runner's profile integration there.
    from test_native_batch import NativeBatchTest
    tests.addTest(NativeBatchTest("test_real_runner_one_failure_is_not_a_green_batch"))
    return tests



class PublicNativeCatalogueChecks(unittest.TestCase):
    def test_fixed_catalogue_has_no_job_parameters(self):
        import copy
        import native_batch as nb
        self.assertEqual(set(nb.PUBLIC_CASES), {"backpack-tool-cycle", "backpack-mob-loot", "chain-capacity", "ssn-cradle-whole-input",
                                                "storage-cooking", "vallumraptor-elder"})
        self.assertEqual(nb.PUBLIC_EMPTY, b'{"version":1,"cases":[]}\n')
        for name, spec in nb.PUBLIC_CASES.items():
            row = dict(case=name, base="a"*40, product="b"*40, product_tree="c"*40,
                       crate_tree="d"*40, owner="e"*40,
                       rows=[dict(path=p, mode="100644", oid="a"*40, bytes=1, sha256="b"*64)
                             for p in nb.public_paths(spec)])
            data = {"version": 1, "cases": [row]}
            env = dict(GITHUB_EVENT_NAME="pull_request", GITHUB_REPOSITORY=nb.PUBLIC_REPOSITORY,
                       PR_HEAD_REPO=nb.PUBLIC_REPOSITORY, PR_DRAFT="true", PR_BASE_REF="main",
                       PR_BASE=row["base"], PR_HEAD="f"*40, PR_TRIAL_BRANCH=f"dot/public-native-catalogue-{name}-"+row["product"])
            raw = json.dumps(data).encode()
            self.assertEqual(nb.public_catalogue(raw, env), (row, spec))
            for key, value in (("PR_HEAD_REPO", "outside/repo"), ("PR_DRAFT", "false"), ("PR_BASE_REF", "other"),
                               ("PR_BASE", "0"*40), ("PR_TRIAL_BRANCH", "dot/public-native-catalogue-extra")):
                with self.assertRaises(ValueError):
                    nb.public_catalogue(raw, dict(env, **{key: value}))
            for change in (dict(command=["unreviewed"]), dict(case="unknown"),
                           dict(rows=[dict(row["rows"][0], path="/tmp/outside"), *row["rows"][1:]]),
                           dict(rows=[dict(row["rows"][0], bytes=-1), *row["rows"][1:]])):
                with self.assertRaises(ValueError):
                    nb.public_catalogue(json.dumps(dict(data, cases=[dict(row, **change)])).encode(), env)
            with self.assertRaises(ValueError):
                nb.public_catalogue(json.dumps(dict(data, cases=[row, row])).encode(), env)
            with self.assertRaises(ValueError):
                nb.public_catalogue(raw.replace(b'"version": 1', b'"version": 1, "version": 1'), env)

    def test_public_runner_argv_exact_existing_profiles_and_source_paths(self):
        import native_batch as nb
        root = Path("/public/repo")
        work = root / "run/ci-public-native"
        expected = {
            "backpack-tool-cycle": ("pwsh", "sophisticated-backpacks-advanced-tool-swapper-key-cycle", 6207, 3, 31132, 11, False),
            "chain-capacity": ("strict-fast", "create-chain-conveyor-configured-capacity-paid", 20270113, 3, 31132, 27, True),
            "backpack-mob-loot": ("strict-fast", "sophisticated-backpacks-configured-mob-loot-paid", 7635, 3, 31132, 11, True),
            "ssn-cradle-whole-input": ("pwsh", "storagenetwork-processing-cradle-whole-input-shortage-paid", 47, 4, 31136, 15, True),
            "storage-cooking": ("pwsh", "sophisticated-storage-manual-recipe-award-paid", 6681, 3, 31134, 16, False),
            "vallumraptor-elder": ("pwsh", "alexscaves-vallumraptor-ordinary-paid-egg-elder", 12345, 4, 31134, 24, True),
        }
        for name, (profile, fixture, seed, view, port, cues, preflight) in expected.items():
            case = nb.PUBLIC_CASES[name]
            self.assertEqual((case["profile"], case["fixture"], case["seed"], case["view"], case["simulation"],
                              case["port"], len(case["cues"]), case["preflight"]),
                             (profile, fixture, seed, view, view, port, cues, preflight))
            argv = nb.public_argv(case, root, work, root/"server", root/"bot", root/"mods", "/usr/bin/python3", "/usr/bin/pwsh")
            path = "tests/scenarios/" + fixture + ".txt"
            if profile == "strict-fast":
                want = ["/usr/bin/python3", "-B", "scripts/fast_scenario.py", path, "--run-dir", str(work),
                        "--port", str(port), "--seed", str(seed), "--view-distance", str(view),
                        "--simulation-distance", str(view), "--compression", "--required-mmc-count", "1",
                        "--strict-proof", "--no-cache", "--fail-fast", "--keep-run-dir", "--exe", str(root/"server"),
                        "--bot-exe", str(root/"bot"), "--mods-dir", str(root/"mods")]
            else:
                want = ["/usr/bin/pwsh", "-NoProfile", "-File", "scripts/scenario.ps1", "-Scenario", path,
                        "-RunDir", "run/ci-public-native", "-Port", str(port), "-Seed", str(seed),
                        "-ViewDistance", str(view), "-SimulationDistance", str(view), "-Compression",
                        "-RequiredMmcCount", "1", "-NoCache", "-FailFast", "-Keep", "-Exe", str(root/"server"),
                        "-BotExe", str(root/"bot"), "-ModsDirectory", str(root/"mods")]
            self.assertEqual(argv, want)

    def test_public_fixed_cradle_clock_and_mob_config_grade(self):
        import hashlib
        import native_batch as nb
        import sys
        cradle = nb.PUBLIC_CASES["ssn-cradle-whole-input"]
        mob = nb.PUBLIC_CASES["backpack-mob-loot"]
        # These are the authored completed IDs, 45 positive sprints and five
        # frozen zero intervals. Only the two unfrozen cold transitions are excluded.
        deltas = [12] * 24 + [0, 180, None, 180, 0, 12, 12, 12, 0, 240, 0, 12, 12, 12, 0, 180, None, 180] + [12] * 10
        self.assertEqual(cradle["completed_clock"], dict(first_id=6801, deltas=deltas))
        self.assertEqual((len(deltas), sum(d or 0 for d in deltas),
                          sum(d is not None and d > 0 for d in deltas), deltas.count(0)),
                         (52, 1440, 45, 5))
        self.assertEqual(len(nb.public_paths(cradle)), 25)
        self.assertEqual(len(nb.public_paths(mob)), 20)
        self.assertEqual(mob["config_file"], {
            "source": "tests/fixtures/sophisticated-backpacks-configured-mob-loot-paid.json",
            "destination": "sophisticated-backpacks/entity-backpacks.json"})
        self.assertIn(mob["config_file"]["source"], nb.public_paths(mob))
        ages = [19]
        for delta in deltas:
            ages.append(ages[-1] + (30 if delta is None else delta))
        def stdout(values):
            return "".join(f"  ok: Completed overworld game time {6801 + i}: {age} tick(s)\n"
                           for i, age in enumerate(values)).encode()
        def grade(body):
            raws = {"inputs.txt": b"synthetic", "scenario.log": b"synthetic", "scenario.stdout": body}
            return nb.public_completed_clock(cradle, nb.public_screen(raws, cradle, Path("/public/server.jar")))
        self.assertTrue(grade(stdout(ages)))
        self.assertFalse(grade(stdout(ages[:-1])))
        self.assertFalse(grade(stdout(ages) + stdout(ages[:1])))
        for index in (1, 25, 52):
            wrong = list(ages)
            wrong[index] += 1
            self.assertFalse(grade(stdout(wrong)))
        self.assertTrue(nb.public_completed_clock(mob, []))
        if not sys.platform.startswith("linux"):
            return
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        for label, case, body, staged_bytes, expect in (
                ("clock-green", cradle, stdout(ages), None, 0),
                ("clock-red", cradle, stdout(ages[:-1]), None, 1),
                ("config-green", mob, b"ok: MOBMAP_ARENA_READY\n", b"exact config", 0),
                ("config-red", mob, b"ok: MOBMAP_ARENA_READY\n", b"wrong config", 1),
                ("config-missing", mob, b"ok: MOBMAP_ARENA_READY\n", None, 1)):
            repo = root/label
            tmp = repo/"tmp"
            work, evidence = repo/"run/ci-public-native", repo/"run/ci-public-native-evidence"
            for path in (tmp, work, evidence):
                path.mkdir(parents=True)
            initial = b"synthetic exact inputs\n"
            (evidence/"inputs.txt").write_bytes(initial)
            (tmp/"scenario.stdout").write_bytes(body)
            raw_log = f"[bot] joined as {case['actor']}\n".encode()
            (work/"scenario.log").write_bytes(raw_log)
            output = tmp/"output"
            output.write_bytes(b"")
            files = {"server.jar": tmp/"server.jar"}
            files["server.jar"].write_bytes(b"synthetic jar")
            rows = []
            if "config_file" in case:
                spec = case["config_file"]
                rows = [dict(path=spec["source"], bytes=len(b"exact config"),
                             sha256=hashlib.sha256(b"exact config").hexdigest())]
                if staged_bytes is not None:
                    path = work/"config"/spec["destination"]
                    path.parent.mkdir(parents=True)
                    path.write_bytes(staged_bytes)
            with patch.object(nb, "public_source_intact", return_value=None):
                rc = nb.public_finish(repo, {"rows": rows}, case, "synthetic", {}, nb.public_runtime(files), files,
                                      initial, tmp, tmp, 0, {"PR_HEAD": "a"*40, "GITHUB_OUTPUT": str(output),
                                                            "CARGO_HOME": str(tmp)})
            self.assertEqual(rc, expect)
            self.assertFalse(work.exists())
            self.assertEqual(output.read_text(), "evidence_ready=true\n")
            self.assertEqual((evidence/"scenario.stdout").read_bytes(), body)
            self.assertEqual((evidence/"scenario.log").read_bytes(), raw_log)
            terminal = (evidence/"terminal.txt").read_text()
            field = "staged_config_exact" if "config_file" in case else "completed_clock_exact"
            self.assertIn(f"{field}={1 - expect}\n", terminal)
            self.assertIn("scenario_rc=0\n", terminal)

    def test_public_evidence_refuses_unreviewed_text_and_preserves_failure(self):
        import native_batch as nb
        case = nb.PUBLIC_CASES["backpack-tool-cycle"]
        raw = {"inputs.txt": b"public\n",
               "scenario.log": b"[scenario] normal-stop exit-code=0\n[bot] joined as ToolCycle\n",
               "scenario.stdout": b"\x1b[32mok: BP_TOOL_CYCLE_ARENA_LOADED\x1b[0m\n"}
        self.assertEqual(nb.public_screen(raw, case, Path("/public/server.jar")),
                         ["synthetic fixture observation: BP_TOOL_CYCLE_ARENA_LOADED", "synthetic normal-stop exit-code=0"])
        self.assertIn(b"\x1b[32m", raw["scenario.stdout"])
        for bad in (b"\x00", b"\xff", b"[bot] joined as WrongActor", b"password=fake-test",
                    b"moddedmc: using local /unapproved.jar resource assets"):
            with self.assertRaises((ValueError, UnicodeError)):
                nb.public_screen(dict(raw, **{"scenario.stdout": bad}), case, Path("/public/server.jar"))
        self.assertEqual(nb.public_outcome(17, True, True), 17)
        self.assertEqual(nb.public_outcome(0, True, False), 1)
        self.assertEqual(nb.public_outcome(0, False, True), 1)
        self.assertEqual(nb.public_outcome(0, True, True), 0)

    def test_public_trusted_physical_gate_and_isolated_import(self):
        import native_batch as nb
        import subprocess
        import sys
        import textwrap
        if not sys.platform.startswith("linux"):
            self.skipTest("public Native trusted tree guard is Linux-only")
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        repo, scratch = root/"repo", root/"scratch"
        repo.mkdir()
        scratch.mkdir()
        for name in ("scripts", ".github"):
            (repo/name).mkdir()
        script = repo/"scripts/known.py"
        script.write_text("pass\n", encoding="utf-8")
        (repo/".github/known.txt").write_text("approved\n", encoding="utf-8")
        (repo/".gitignore").write_text("scripts/__pycache__/\n", encoding="utf-8")
        def git(*args):
            return subprocess.check_output(["git", "-C", str(repo), *args])
        git("init", "-q")
        git("add", ".")
        git("-c", "user.name=Test", "-c", "user.email=test@invalid.example", "commit", "-qm", "fixture")
        base = git("rev-parse", "HEAD").decode().strip()
        workflow = (nb.ROOT/".github/workflows/ci.yml").read_text(encoding="utf-8")
        guard = textwrap.dedent(workflow.split("# public-native trusted tree begin\n", 1)[1].split(
            "          # public-native trusted tree end", 1)[0])
        def shell():
            return subprocess.run(["bash", "-c", "set -euo pipefail\n"+guard+'\npublic_native_trusted_tree "$@"',
                                   "guard", str(repo), base, str(scratch)], capture_output=True).returncode
        self.assertEqual(shell(), 0)
        nb.public_trusted_current(repo, base)
        script.write_text("changed\n", encoding="utf-8")
        self.assertNotEqual(shell(), 0)
        with self.assertRaises(ValueError):
            nb.public_trusted_current(repo, base)
        script.write_text("pass\n", encoding="utf-8")
        shadow = repo/"scripts/__pycache__"
        shadow.mkdir()
        (shadow/"known.pyc").write_bytes(b"synthetic ignored file")
        self.assertNotEqual(shell(), 0)
        with self.assertRaises(ValueError):
            nb.public_trusted_current(repo, base)
        (shadow/"known.pyc").unlink()
        shadow.rmdir()
        script.unlink()
        other = root/"other.py"
        other.write_text("pass\n", encoding="utf-8")
        script.symlink_to(other)
        self.assertNotEqual(shell(), 0)
        with self.assertRaises(ValueError):
            nb.public_trusted_current(repo, base)
        script.unlink()
        script.write_text("pass\n", encoding="utf-8")
        self.assertEqual(shell(), 0)
        nb.public_trusted_current(repo, base)
        # The actual shared code must work with no user/system site packages.
        proc = subprocess.run([sys.executable, "-I", "-S", "-B", "-c",
                               'import importlib.util, sys; from pathlib import Path; script=Path.cwd()/"scripts/native_batch.py"; '
                               'sys.path.append(str(script.parent)); spec=importlib.util.spec_from_file_location("native_batch", script); '
                               'm=importlib.util.module_from_spec(spec); sys.modules[spec.name]=m; spec.loader.exec_module(m); '
                               'assert len(m.PUBLIC_CASES)==6'],
                              cwd=nb.ROOT, capture_output=True)
        self.assertEqual(proc.returncode, 0, proc.stderr.decode(errors="replace")[-800:])

    def test_public_admission_with_real_git_product_trial_and_merge(self):
        import copy
        import hashlib
        import subprocess
        import sys
        import native_batch as nb
        if not sys.platform.startswith("linux"):
            self.skipTest("public Native Git custody is Linux-only")
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        repo = root / "repo"
        repo.mkdir()
        def git_at(cwd, *args):
            return subprocess.check_output(["git", "-C", str(cwd), "-c", "commit.gpgsign=false",
                                            "-c", "user.name=Test", "-c", "user.email=test@invalid.example", *args])
        def git(*args):
            return git_at(repo, *args).decode().strip()
        def rev(*args):
            return git("rev-parse", *args)
        git("init", "-q")
        git("config", "remote.origin.url", "https://github.com/devmogged/moddedMC-rust.git")
        name = "backpack-tool-cycle"
        case = nb.PUBLIC_CASES[name]
        for rel in nb.public_paths(case):
            path = repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"fixture\n")
        catalogue = repo / nb.PUBLIC_CATALOGUE
        catalogue.parent.mkdir(parents=True, exist_ok=True)
        catalogue.write_bytes(nb.PUBLIC_EMPTY)
        git("add", "--", *nb.public_paths(case), nb.PUBLIC_CATALOGUE)
        owner = repo / "engine/pumpkin"
        owner.mkdir()
        git_at(owner, "init", "-q")
        (owner / "owner.txt").write_bytes(b"synthetic owner\n")
        git_at(owner, "add", "owner.txt")
        git_at(owner, "commit", "-qm", "owner")
        owner_rev = git_at(owner, "rev-parse", "HEAD").decode().strip()
        git("update-index", "--add", "--cacheinfo", f"160000,{owner_rev},engine/pumpkin")
        git("commit", "-qm", "base")
        base = rev("HEAD")
        changed = case["source_paths"][2]
        (repo / changed).write_bytes(b"product\n")
        git("add", "--", changed)
        git("commit", "-qm", "reviewed product")
        product = rev("HEAD")
        rows = []
        for rel in nb.public_paths(case):
            data = (repo / rel).read_bytes()
            rows.append(dict(path=rel, mode="100644", oid=rev(product + ":" + rel), bytes=len(data),
                             sha256=hashlib.sha256(data).hexdigest()))
        row = dict(case=name, base=base, product=product, product_tree=rev(product+"^{tree}"),
                   crate_tree=rev(product+":mods/"+case["crate"]), owner=owner_rev, rows=rows)
        local_git = nb.public_git
        def admit(data, *, extra=False, wrong_merge_order=False):
            git("checkout", "-q", "--detach", data["product"])
            catalogue.write_text(json.dumps({"version": 1, "cases": [data]}), encoding="utf-8")
            git("add", "--", nb.PUBLIC_CATALOGUE)
            if extra:
                (repo/"extra.txt").write_bytes(b"not a catalogue-only child\n")
                git("add", "--", "extra.txt")
            git("commit", "-qm", "trial")
            head = rev("HEAD")
            first, second = (head, base) if wrong_merge_order else (base, head)
            merged = git("commit-tree", rev("HEAD^{tree}"), "-p", first, "-p", second, "-m", "merge")
            git("checkout", "-q", "--detach", merged)
            branch = f"dot/public-native-catalogue-{name}-" + data["product"]
            env = dict(GITHUB_EVENT_NAME="pull_request", GITHUB_REPOSITORY=nb.PUBLIC_REPOSITORY,
                       PR_HEAD_REPO=nb.PUBLIC_REPOSITORY, PR_DRAFT="true", PR_BASE_REF="main",
                       PR_BASE=base, PR_HEAD=head, PR_TRIAL_BRANCH=branch)
            refs = {"refs/heads/main": base, "refs/heads/"+branch: head,
                    "refs/heads/"+case["product_branch"]: data["product"]}
            def public_git(cwd, *args):
                # Only the public network reads are substituted. All object, mode, tree,
                # nested owner, parent, diff and physical checks use real local Git.
                if args[:1] == ("ls-remote",):
                    return f"{refs[args[-1]]}\t{args[-1]}\n".encode()
                if args[:1] == ("fetch",):
                    self.assertEqual(args, ("fetch", "--no-tags", "--no-recurse-submodules", "--depth=16", "origin", data["product"]))
                    return b""
                return local_git(cwd, *args)
            with patch.object(nb, "public_git", side_effect=public_git):
                return nb.public_admission(repo, env)
        actual = admit(row)
        self.assertEqual(actual[:2], (row, case))
        self.assertEqual(actual[3], {r["path"]: r["sha256"] for r in rows})
        with self.assertRaisesRegex(ValueError, "merge parents"):
            admit(row, wrong_merge_order=True)
        with self.assertRaisesRegex(ValueError, "changes more"):
            admit(row, extra=True)
        for key, val in (("sha256", "0"*64), ("mode", "100755")):
            bad = copy.deepcopy(row)
            bad["rows"][0][key] = val
            with self.assertRaisesRegex(ValueError, "source identity"):
                admit(bad)
        unrelated = git("commit-tree", row["product_tree"], "-m", "unrelated product")
        with self.assertRaises(subprocess.CalledProcessError):
            admit(dict(row, product=unrelated))
        self.assertEqual(admit(row)[3], actual[3])
        path = repo / changed
        path.write_bytes(b"altered\n")
        with self.assertRaisesRegex(ValueError, "source identity"):
            nb.public_sources(repo, product, rows)
        path.write_bytes(b"product\n")
        path.chmod(0o755)
        with self.assertRaisesRegex(ValueError, "source identity"):
            nb.public_sources(repo, product, rows)

    def test_public_fixed_effective_cargo_and_toolchain_controls(self):
        import native_batch as nb
        import sys
        if not sys.platform.startswith("linux"):
            self.skipTest("public Native config custody is Linux-only")
        parent = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        root, cargo = parent/"repo", parent/"cargo-home"
        cargo.mkdir()
        for cwd in (root, root/"engine"):
            (cwd/".cargo").mkdir(parents=True)
            (cwd/".cargo/config.toml").write_bytes(b"# synthetic\n")
        (root/"rust-toolchain.toml").write_bytes(b"[toolchain]\nchannel = \"1.100.0\"\n")
        nb.public_effective_build_controls(root, cargo)
        (parent/".cargo").mkdir()
        for path in (root/".cargo/config", root/"engine/.cargo/config", parent/".cargo/config.toml",
                     cargo/"credentials.toml", root/"rust-toolchain", root/"engine/rust-toolchain",
                     root/"engine/rust-toolchain.toml"):
            path.write_bytes(b"synthetic marker only\n")
            with self.assertRaises(ValueError):
                nb.public_effective_build_controls(root, cargo)
            path.unlink()
        nb.public_effective_build_controls(root, cargo)

    def test_public_cooking_staged_seven_exact_regular_members(self):
        import hashlib
        import native_batch as nb
        import sys
        if not sys.platform.startswith("linux"):
            self.skipTest("public Native regular-file guard is Linux-only")
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        case = nb.PUBLIC_CASES["storage-cooking"]
        rows = []
        for name in case["datapack_members"]:
            path = root/name
            path.parent.mkdir(parents=True, exist_ok=True)
            body = b"synthetic public member\n"
            path.write_bytes(body)
            rows.append(dict(path="tests/fixtures/"+case["fixture"]+"/"+name, bytes=len(body),
                             sha256=hashlib.sha256(body).hexdigest()))
        self.assertEqual(len(rows), 7)
        self.assertTrue(nb.public_datapack(case, rows, root))
        extra = root/"unexpected.txt"
        extra.write_bytes(b"x")
        with self.assertRaises(ValueError):
            nb.public_datapack(case, rows, root)
        extra.unlink()
        (root/"pack.mcmeta").write_bytes(b"changed")
        with self.assertRaises(ValueError):
            nb.public_datapack(case, rows, root)

    def test_public_actual_retention_path_mocked_runner_red_and_unsafe(self):
        import native_batch as nb
        import sys
        if not sys.platform.startswith("linux"):
            self.skipTest("public Native evidence cleanup is Linux-only")
        parent = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        case = nb.PUBLIC_CASES["backpack-tool-cycle"]
        for label, rc, raw_stdout, want in (
                ("red", 7, b"ok: BP_TOOL_CYCLE_ARENA_LOADED\n", 7),
                ("unsafe", 0, b"[bot] joined as WrongActor\n", 1)):
            root = parent/label
            root.mkdir()
            runner, tmp = root/"runner", root/"runner/tmp"
            tmp.mkdir(parents=True)
            work, evidence = root/"run/ci-public-native", root/"run/ci-public-native-evidence"
            work.mkdir(parents=True)
            evidence.mkdir()
            initial = b"public synthetic inputs\n"
            (evidence/"inputs.txt").write_bytes(initial)
            raw_log = b"[scenario] normal-stop exit-code=0\n[bot] joined as ToolCycle\n"
            (work/"scenario.log").write_bytes(raw_log)
            (tmp/"scenario.stdout").write_bytes(raw_stdout)
            output = runner/"output"
            output.write_bytes(b"")
            files = {}
            for name in ("server.jar", "pack-dev", "moddedmc-bot", "sophisticated-backpacks.mmc"):
                path = tmp/name
                path.write_bytes(b"synthetic ordinary artifact")
                files[name] = path
            runtime = nb.public_runtime(files)
            with patch.object(nb, "public_source_intact", return_value=None):
                actual = nb.public_finish(root, {"rows": []}, case, "synthetic", {}, runtime, files, initial,
                                          tmp, runner, rc, {"PR_HEAD": "a"*40, "GITHUB_OUTPUT": str(output),
                                                            "CARGO_HOME": str(tmp)})
            self.assertEqual(actual, want)
            self.assertFalse(work.exists())
            if label == "red":
                self.assertEqual(output.read_text(), "evidence_ready=true\n")
                self.assertEqual((evidence/"scenario.log").read_bytes(), raw_log)
                self.assertEqual((evidence/"scenario.stdout").read_bytes(), raw_stdout)
                self.assertIn("scenario_rc=7\n", (evidence/"terminal.txt").read_text())
                self.assertEqual({p.name for p in evidence.iterdir()},
                                 {"inputs.txt", "scenario.log", "scenario.stdout", "terminal.txt"})
            else:
                self.assertEqual(output.read_bytes(), b"")
                self.assertFalse((evidence/"scenario.log").exists())

class CohortChecks(unittest.TestCase):
    def setUp(self):
        self.repo = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.rev = "a" * 40

    def test_cohort_work_conservation_and_failure_isolation(self):
        import threading
        import importer_cohort as q
        barrier = threading.Barrier(2)
        seen, updates = [], {}
        tasks = {name: dict(id=name, kind=kind, jobs=jobs, after=after) for name, kind, jobs, after in
                 [("a", "native", 2, []), ("b", "native", 1, []), ("child", "stock", 0, ["a"]),
                  ("other", "stock", 0, ["b"]), ("later", "stock", 0, ["other"])]}
        def work(row):
            if row["id"] in ("a", "b"):
                barrier.wait(timeout=5)
            seen.append(row["id"])
            return {"ok": row["id"] != "a"}
        self.assertFalse(q.drain(tasks, 3, work, lambda n, event: updates.setdefault(n, []).append(event)))
        self.assertNotIn("child", seen)
        self.assertLess(seen.index("other"), seen.index("later"))
        self.assertEqual(updates["child"][-1]["status"], "blocked")
        self.assertEqual([e["status"] for e in updates["other"]], ["eligible", "running", "passed"])

    def test_verify_tracked_bytes_with_real_git(self):
        import subprocess
        import importer_cohort as q
        def git(*args):
            return subprocess.check_output(["git", "-C", str(self.repo), *args]).decode().strip()
        git("init", "-q")
        data = self.repo / "check.txt"
        data.write_bytes(b"fixture\n")
        scene = self.repo / "tests" / "client" / "demo.txt"
        scene.parent.mkdir(parents=True)
        scene.write_text("# packages: demo.mmc\nconfig-file ../owned.toml demo.toml\n", encoding="utf-8")
        dep = self.repo / "tests" / "owned.toml"
        dep.write_bytes(b"owner\n")
        git("add", "check.txt", "tests")
        git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "tracked")
        oid = git("rev-parse", "HEAD")
        self.assertEqual(q.tracked(self.repo, oid, "check.txt"), data)
        q.stock_fixture_inputs(self.repo, oid, scene, ["demo.mmc"])
        dep.write_text("changed\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "regular file"):
            q.stock_fixture_inputs(self.repo, oid, scene, ["demo.mmc"])
        data.write_bytes(b"new bytes\n")
        with self.assertRaisesRegex(ValueError, "regular file"):
            q.tracked(self.repo, oid, "check.txt")

    def test_cohort_no_shell_cyclic_plan_or_unapproved_revision(self):
        import copy
        import importer_cohort as q
        plan = dict(version=1, revision=self.rev, tasks=[dict(id="a", kind="check", package="counter", after=[])])
        q.precheck(plan, 1)
        bad = copy.deepcopy(plan)
        bad["tasks"][0]["after"] = ["a"]
        with self.assertRaises(ValueError):
            q.precheck(bad, 1)
        for change in [dict(command="date"), dict(kind="shell"), dict(after=["missing"])]:
            bad = copy.deepcopy(plan)
            bad["tasks"][0].update(change)
            with self.assertRaises(ValueError):
                q.precheck(bad, 1)
        path = self.repo / "plan.json"
        path.write_text(json.dumps(plan), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "changed plan"):
            q.read_json(path, "0" * 64)
        with self.assertRaises(ValueError):
            q.reserve({30001}, 30000)


    def test_cohort_native_v3_python_runner_precheck_and_prep(self):
        import hashlib
        import importer_cohort as q
        import native_batch as nb

        runner = self.repo / "python_runner.sh"
        runner.write_bytes(b"#!/bin/sh\nexit 0\n")
        runner.chmod(0o755)
        runner_sha = hashlib.sha256(runner.read_bytes()).hexdigest()

        manifest_obj = {
            "version": 3,
            "revision": self.rev,
            "profile": "importer",
            "python_sha256": runner_sha,
            "server": {"path": "/tmp/server", "sha256": "1" * 64},
            "bot": {"path": "/tmp/bot", "sha256": "2" * 64},
            "mods_directory": "/tmp/mods",
            "packages": ["sample"],
            "asset_jars": [],
            "cases": [{"name": "sample", "port": 30010, "seed": 1}],
        }
        manifest_path = self.repo / "native_v3.json"
        nb.put(manifest_path, manifest_obj)
        manifest_sha = hashlib.sha256(manifest_path.read_bytes()).hexdigest()

        plan = {
            "version": 1,
            "revision": self.rev,
            "tasks": [{
                "id": "fast-native",
                "kind": "native",
                "after": [],
                "manifest": {"path": str(manifest_path), "sha256": manifest_sha},
                "python": str(runner),
                "jobs": 1,
            }],
        }
        q.precheck(plan, 2)
        admitted_manifest, admitted_runner = q.prep(plan["tasks"][0], self.repo, self.rev)
        self.assertEqual(admitted_manifest["version"], 3)
        self.assertEqual(admitted_runner, runner.resolve())

        bad_both = {
            "version": 1,
            "revision": self.rev,
            "tasks": [{
                "id": "bad-both",
                "kind": "native",
                "after": [],
                "manifest": {"path": str(manifest_path), "sha256": manifest_sha},
                "python": str(runner),
                "pwsh": str(runner),
                "jobs": 1,
            }],
        }
        with self.assertRaisesRegex(ValueError, "exactly one of pwsh or python"):
            q.precheck(bad_both, 2)

        bad_mismatch = {
            "id": "bad-mismatch",
            "kind": "native",
            "after": [],
            "manifest": {"path": str(manifest_path), "sha256": manifest_sha},
            "pwsh": str(runner),
            "jobs": 1,
        }
        with self.assertRaisesRegex(ValueError, "v3 manifest requires python runner"):
            q.prep(bad_mismatch, self.repo, self.rev)


    def test_cohort_stock_batch_precheck_and_parallel_stock_slots(self):
        import threading
        import importer_cohort as q

        kit = {
            "server": {"path": "/tmp/server", "sha256": "1" * 64},
            "bot": {"path": "/tmp/bot", "sha256": "2" * 64},
            "mods_directory": "/tmp/mods",
            "packages": {"sample.mmc": "3" * 64},
            "asset_jars": [],
        }
        rig = {
            "gradle_home": "/tmp/gradle",
            "java": {"path": "/tmp/java", "sha256": "4" * 64},
            "pwsh": {"path": "/tmp/pwsh", "sha256": "5" * 64},
            "companion": {"path": "/tmp/comp.jar", "sha256": "6" * 64},
        }
        harness = {"path": "/tmp/harness", "sha256": "7" * 64}
        plan = {
            "version": 1,
            "revision": self.rev,
            "tasks": [
                {"id": "batch-a", "kind": "stock", "after": [], "scenarios": ["mod/s1", "mod/s2"],
                 "port": 31000, "kit": kit, "harness": harness, "rigs": False, "rig": rig},
                {"id": "batch-b", "kind": "stock", "after": [], "scenarios": ["mod/s3"],
                 "port": 31004, "kit": kit, "harness": harness, "rigs": False, "rig": rig},
            ],
        }
        tasks, ports = q.precheck(plan, 2)
        self.assertEqual(ports, {31000, 31001, 31002, 31003, 31004, 31005})

        bad_overlap = {
            "version": 1,
            "revision": self.rev,
            "tasks": [
                {"id": "batch-a", "kind": "stock", "after": [], "scenarios": ["mod/s1", "mod/s2"],
                 "port": 31000, "kit": kit, "harness": harness, "rigs": False, "rig": rig},
                {"id": "batch-b", "kind": "stock", "after": [], "scenario": "mod/s3",
                 "port": 31002, "kit": kit, "harness": harness, "rigs": False, "rig": rig},
            ],
        }
        with self.assertRaisesRegex(ValueError, "overlapping"):
            q.precheck(bad_overlap, 2)

        barrier = threading.Barrier(2, timeout=5)
        updates = {}
        def run(row):
            barrier.wait()
            return {"ok": True}
        ok = q.drain(tasks, 2, run, lambda n, e: updates.setdefault(n, []).append(e), stock_slots=2)
        self.assertTrue(ok)
        self.assertEqual([e["status"] for e in updates["batch-a"]], ["eligible", "running", "passed"])
        self.assertEqual([e["status"] for e in updates["batch-b"]], ["eligible", "running", "passed"])

    def test_cohort_duplicate_cannot_relaunch_after_unknown_result(self):
        import importer_cohort as q
        plan = dict(version=1, revision=self.rev, tasks=[dict(id="one", kind="check", package="absent", after=[])])
        self.assertEqual(q.dispatch(plan, 1, self.repo, False), 1)
        root = self.repo / "run/importer-cohorts" / q.digest_obj(plan)
        self.assertEqual(json.loads((root / "one/state.json").read_bytes())["status"], "blocked")
        (root / "result.json").unlink()  # Simulate loss of terminal receipt, not permission to replay.
        prior = q.status(plan, self.repo)
        self.assertEqual(prior["status"], "unconfirmed")
        self.assertEqual(prior["tasks"]["one"]["status"], "blocked")
        self.assertIn("reason", prior["tasks"]["one"])
        with self.assertRaises(FileExistsError):
            q.dispatch(plan, 1, self.repo, False)

    def test_stock_requires_actual_package_set_on_every_boot(self):
        import hashlib
        import importer_cohort as q
        run = self.repo / "trial" / "case"
        server = run / "server"
        mods = server / "mods"
        mods.mkdir(parents=True)
        (mods / "sample.mmc").write_bytes(b"demo")
        expected = {"mods_directory": str(mods), "packages": {"sample.mmc": hashlib.sha256(b"demo").hexdigest()}}
        scene = self.repo / "scene.txt"
        scene.write_text("start\n", encoding="utf-8")
        report = dict(directory=str(run), scenario=str(scene), artifacts=["launcher.log", "server/console-1.log", "server/console.log"])
        (run / "report.json").write_text(json.dumps(report), encoding="utf-8")
        (run / "launcher.log").write_text("stock launcher\n", encoding="utf-8")
        raw = ("INFO moddedmc: loaded sample 1.0 from mods/sample.mmc\n"
               "INFO moddedmc: loaded 1 mods in 1ms\nStarted server; took 0s\n")
        for name in ("console-1.log", "console.log"):
            (server / name).write_text(raw, encoding="utf-8")
        self.assertEqual(q.stock_boots(report, run.parent, expected, scene), 2)
        # A reused client's earlier launcher log is not current case authority.
        import shutil
        report.update(status="PASS", steps=[dict(step="client click", status="PASS")])
        (run / "report.json").write_text(json.dumps(report), encoding="utf-8")
        other = self.repo / "other.txt"
        other.write_text("start\n", encoding="utf-8")
        warm = run.parent / "second"
        shutil.copytree(server, warm / "server")
        second = dict(report, directory=str(warm), scenario=str(other), artifacts=report["artifacts"][1:])
        (warm / "report.json").write_text(json.dumps(second), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "actual launcher log mismatch"):
            q.stock_batch([report, second], 0, [scene, other], run.parent, expected)
        other.write_text("client-config-file options.txt options.txt\nstart\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "actual launcher log mismatch"):
            q.stock_batch([report, second], 0, [scene, other], run.parent, expected)
        # A distinct fresh case can prove its own launcher and retained boots.
        (warm / "launcher.log").write_text("second fresh launcher\n", encoding="utf-8")
        second["artifacts"] = ["launcher.log", *second["artifacts"]]
        (warm / "report.json").write_text(json.dumps(second), encoding="utf-8")
        batch = q.stock_batch([report, second], 0, [scene, other], run.parent, expected)
        self.assertEqual([r["verified_package_boots"] for r in batch], [2, 2])
        self.assertEqual([r["launcher"] for r in batch], [str(run / "launcher.log"), str(warm / "launcher.log")])
        failed = q.stock_batch([report, second], 7, [scene, other], run.parent, expected)
        self.assertEqual([r["status"] for r in failed], ["failed", "failed"])
        self.assertTrue(all("verified_package_boots" not in r for r in failed))
        (server / "console-1.log").write_text(raw + "moddedmc: sample: registration failed\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "registration failure"):
            q.stock_boots(report, run.parent, expected, scene)
        (server / "console-1.log").write_text("Started server; took 0s\n" + raw, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "boot kit"):
            q.stock_boots(report, run.parent, expected, scene)

    def test_actual_importer_entrypoint_and_privacy_guard(self):
        import importer_cohort as q
        import subprocess
        import sys
        plan = self.repo / "plan.json"
        plan.write_bytes(b"{}")
        cli = Path(port_batch.__file__).resolve()
        proc = subprocess.run([sys.executable, "-B", str(cli), "--run-cohort", str(plan),
                              "--sha256", "0" * 64], capture_output=True, cwd=self.repo)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn(b"changed plan", proc.stderr)
        with self.assertRaisesRegex(ValueError, "Drive"):
            q.check_mountinfo("30 25 0:9 / /content/drive rw - fuse.drive DriveFS ro\n")
        q.check_mountinfo("20 5 0:1 / /content rw - ext4 tmp rw\n")


class GameplayChecks(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_actions, "TESTS", self.root))
        self.fixture = self.root / "scenarios/place.txt"
        self.fixture.parent.mkdir()
        self.fixture.write_text("mods target\\mods\\demo.mmc target/mods/food.mmc\n")
        self.jar = self.root / "original.jar"
        with zipfile.ZipFile(self.jar, "w") as release:
            release.writestr("fabric.mod.json", '{"id":"demo"}')
        self.entries = [dict(port=str(self.root / "demo"), jar=str(self.jar))]

    def package(self, name, **manifest):
        with zipfile.ZipFile(self.root / f"{name}.mmc", "w") as archive:
            archive.writestr("mod.json", json.dumps({"id": name, **manifest}))

    def test_shared_steps_pin_inputs_and_report_the_failing_fragment_line(self):
        shared = self.root / "fixtures/scenario-steps/dock.txt"
        shared.parent.mkdir(parents=True)
        shared.write_text("# Shared\ncmd station 1 2 3\nexpect Docked\n")
        self.fixture.write_text("start\nsteps dock\nstop\n")
        digest, steps = port_checks.fixture_input(self.fixture)
        log = self.root / "error.log"
        log.write_text("> start\n> cmd station 1 2 3\n> expect Docked\n  FAIL: missing\n")
        first = port_checks.first_failure(log, "failed", steps=steps)
        self.assertEqual((first["source"], first["line"]), ("tests/fixtures/scenario-steps/dock.txt", 3))
        shared.write_text("cmd station 4 5 6\nexpect Docked\n")
        self.assertNotEqual(digest, port_checks.fixture_input(self.fixture)[0])
        for step in ["steps dock", "start", "MODS target/mods/different.mmc", "config-file source dest"]:
            shared.write_text(step)
            with self.assertRaisesRegex(ValueError, "invalid gameplay step"):
                port_checks.fixture_input(self.fixture)
        self.fixture.write_text("steps ../dock\n")
        with self.assertRaisesRegex(ValueError, "invalid steps directive"):
            port_checks.fixture_input(self.fixture)

    def test_source_listing_checks_each_fixture_without_compiling_or_adopting_other_ports(self):
        self.enterContext(patch.object(port_checks.port_trial, "ROOT", self.root))
        for name in ("demo", "food"):
            port = self.root / "mods" / name
            port.mkdir(parents=True)
            (port / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n')
        (self.root / "scripts").mkdir()
        (self.root / "scripts/mod-dependencies.json").write_text('{"demo":["food"]}')
        (self.fixture.parent / "broken.txt").write_text("mods target/mods/demo.mmc\n")
        command = [str(self.jar), "--port-dir", str(self.root / "mods/demo"), "--verify-actions",
                   "--scenario", "*", "--list-scenarios", "--json"]
        with patch.object(port_checks.port_trial, "build_workspace_mods") as build, redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_batch.main(command), 1)
        build.assert_not_called()
        broken, ready = json.loads(log.getvalue())["cases"]
        self.assertEqual(broken["reason"], "missing native dependencies: food by demo")
        self.assertEqual(ready["dependencies"], {"food": [], "demo": ["food"]})
        with self.assertRaisesRegex(ValueError, "expected workspace port"):
            port_checks.workspace_dependencies(self.entries, ["demo", "food"])
        self.package("demo", dependencies=["food"])
        self.package("food")
        command.insert(4, str(self.root))
        with redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_batch.main(command), 1)
        self.assertEqual(json.loads(log.getvalue())["cases"], [broken, ready])

    def test_workspace_pack_finds_a_renamed_crate_without_adopting_manifest_paths(self):
        trial = port_checks.port_trial
        self.enterContext(patch.object(trial, "ROOT", self.root))
        (self.root / "scripts").mkdir()
        (self.root / "scripts/mod-dependencies.json").write_text('{"port-chunky":["demo"]}')
        port = self.root / "mods/chunky"
        other = self.root / "mods/demo"
        for path, package in ((port, "port-chunky"), (other, "demo")):
            path.mkdir(parents=True)
            (path / "Cargo.toml").write_text(f'[package]\nname = "{package}"\n')
        names = ["demo", "port-chunky"]
        graph = {"port-chunky": ["demo"], "demo": []}
        self.assertEqual(port_checks.workspace_dependencies([dict(port=port)], names), graph)
        self.assertEqual(port_checks.workspace_dependencies([dict(port=other)], names), graph)
        with patch.object(trial.shutil, "which", return_value="pwsh"), patch.object(trial, "run_script") as run:
            batch = self.root / "trial"
            batch.mkdir()
            self.assertEqual(trial.build_workspace_mods(batch, names), {})
            direct, alias = (call.args[2] for call in run.call_args_list)
            self.assertNotIn("-ManifestPath", direct)
            self.assertEqual(alias[alias.index("-ManifestPath") + 1], port / "Cargo.toml")
        outside = self.root / "external"
        outside.mkdir()
        (outside / "Cargo.toml").write_bytes((port / "Cargo.toml").read_bytes())
        with self.assertRaisesRegex(ValueError, "expected workspace port"):
            port_checks.workspace_dependencies([dict(port=outside)], names)
        duplicate = self.root / "mods/duplicate"
        duplicate.mkdir()
        (duplicate / "Cargo.toml").write_bytes((port / "Cargo.toml").read_bytes())
        with self.assertRaisesRegex(ValueError, "ambiguous workspace package"):
            port_checks.workspace_dependencies([], names)

    def test_only_local_scenarios_can_request_a_reviewed_fixture_build(self):
        self.enterContext(patch.object(port_checks.port_trial, "ROOT", self.root))
        subject = self.root / "mods/create"
        subject.mkdir(parents=True)
        (subject / "Cargo.toml").write_text('[package]\nname = "create"\n')
        (self.root / "scripts").mkdir()
        (self.root / "scripts/mod-dependencies.json").write_text("{}")
        helper = self.root / "tests/fixtures/abi-block-tooltips"
        (helper / "src").mkdir(parents=True)
        for name in ("pack.ps1", "Cargo.toml", "Cargo.lock", "src/lib.rs"):
            (helper / name).touch()
        (helper.parent / "pack-profile.toml").touch()
        self.fixture.write_text("mods target/mods/create.mmc target/mods/abi_tooltip.mmc\n")
        (self.fixture.parent / "ordinary.txt").write_text("mods target/mods/create.mmc\n")
        entries = [dict(port=str(subject), jar=str(self.jar))]
        args = SimpleNamespace(scenario=["place", "ordinary"], with_package=["abi_tooltip"])
        rows = port_checks.select(entries, args)["cases"]
        port_checks.preflight(entries, None, rows)
        blocked, ready = rows
        self.assertIn("missing workspace package abi_tooltip", blocked["reason"])
        self.assertEqual(ready["fixtures"], ["abi_tooltip"])
        self.assertEqual(ready["dependencies"], {"abi_tooltip": ["create"], "create": []})
        with self.assertRaisesRegex(ValueError, "missing native dependencies"):
            port_checks.workspace_dependencies(entries, ["abi_tooltip"], ready["fixtures"])
        (helper / "Cargo.lock").unlink()
        with self.assertRaisesRegex(ValueError, "missing fixture input"):
            port_checks.workspace_dependencies(entries, ready["packages"], ready["fixtures"])

    def test_fixture_uses_the_dll_reported_for_its_own_manifest(self):
        manifest, log = self.root / "Cargo.toml", self.root / "build.log"
        dll = self.root / "probe.dll"
        dll.touch()
        artifact = dict(reason="compiler-artifact", manifest_path=str(manifest), fresh=True,
                        target=dict(kind=["cdylib"]), filenames=[str(dll), str(dll) + ".lib"])
        wrong = dict(artifact, manifest_path=str(self.root / "other/Cargo.toml"))
        log.write_text("  Finished\n" + json.dumps(wrong) + "\n" + json.dumps(artifact) + "\n")
        self.assertEqual(port_check_fixtures.artifact_path(manifest, log), dll)
        log.write_text(json.dumps(wrong))
        with self.assertRaisesRegex(ValueError, "expected one fixture library"):
            port_check_fixtures.artifact_path(manifest, log)

    def test_trusted_pack_expands_for_boot_and_gameplay_and_replay_pins_the_names(self):
        requested = self.root / "names.json"
        requested.write_text('["storage","demo","food"]')
        for selection in (["--pack-boot"], ["--scenario", "place"]):
            _, args, _ = port_batch.parse_args([str(self.jar), "--port-dir", "demo", "--verify-actions",
                                               str(self.root), "--with-package", "food", "--with-pack",
                                               str(requested), *selection])
            report = port_checks.select(self.entries, args)
            self.assertEqual(report["cases"][0]["packages"], ["demo", "food", "storage"])
            command = port_checks.replay(args, report)
            self.assertNotIn(str(requested), command)
            self.assertEqual(command[-2:], ["--with-package", "storage"])
        for invalid in ([], ["storage", "storage"], ["../outside"], ["@more"], [42], {"port": "storage"}):
            requested.write_text(json.dumps(invalid))
            with self.assertRaises(ValueError):
                port_checks.support_pack(requested)

    def test_native_manifest_and_explicit_list_select_the_same_workspace_and_replay(self):
        self.enterContext(patch.object(port_checks.port_trial, "ROOT", self.root))
        for folder, name in (("demo", "demo"), ("chunky", "port-chunky")):
            port = self.root / "mods" / folder
            port.mkdir(parents=True)
            (port / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n')
        pack = self.root / "packs/demo/pack.toml"
        pack.parent.mkdir(parents=True)
        pack.write_text('[mods]\ndemo = { path = "../../mods/demo" }\n'
                        'port-chunky = { path = "../../mods/chunky" }\n')
        names = self.root / "names.json"
        names.write_text('["port-chunky", "demo"]')
        (self.root / "scripts").mkdir()
        (self.root / "scripts/mod-dependencies.json").write_text('{"port-chunky": ["demo"]}')
        commands = []
        entries = [dict(port=str(self.root / "mods/demo"), jar=str(self.jar))]
        for selected in (pack, names):
            _, args, _ = port_batch.parse_args([str(self.jar), "--port-dir", str(self.root / "mods/demo"),
                                               "--verify-actions", "--pack-boot", "--with-pack", str(selected),
                                               "--list-scenarios", "--json"])
            report = port_checks.select(entries, args)
            port_checks.preflight(entries, None, report["cases"])
            self.assertEqual(report["cases"][0]["dependencies"], {"demo": [], "port-chunky": ["demo"]})
            commands.append(port_checks.replay(args, report))
        self.assertEqual(commands[0], commands[1])
        self.assertNotIn(str(pack), commands[0])

    def test_native_manifest_cannot_redirect_crates_or_hide_duplicate_names(self):
        self.enterContext(patch.object(port_checks.port_trial, "ROOT", self.root))
        pack = self.root / "packs/demo/pack.toml"
        pack.parent.mkdir(parents=True)
        port = self.root / "mods/demo"
        port.mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname = "demo"\n')
        local = 'demo = { path = "../../mods/demo" }'
        for entry in ("", 'missing = {path = "../../mods/missing"}', 'demo = {path = "/external/demo"}',
                      'demo = {path = "../../mods/other"}', 'demo = {path = "../../mods/demo", git = "other"}',
                      'demo = "external"', local + "\n" + local):
            pack.write_text("[mods]\n" + entry)
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                port_checks.support_pack(pack)
        pack.write_text("[mods]\n" + local)
        outside = self.root / "pack.toml"
        outside.write_bytes(pack.read_bytes())
        with self.assertRaisesRegex(ValueError, "packs/"):
            port_checks.support_pack(outside)
        duplicate = self.root / "mods/other"
        duplicate.mkdir()
        (duplicate / "Cargo.toml").write_bytes((port / "Cargo.toml").read_bytes())
        with self.assertRaisesRegex(ValueError, "ambiguous workspace package"):
            port_checks.support_pack(pack)

    def test_boot_preflight_only_uses_explicit_providers_and_replays_the_same_set(self):
        self.package("demo", dependencies=["storage"])
        self.package("storage")
        (self.root / "unrelated.mmc").write_bytes(b"invalid")
        args = SimpleNamespace(scenario=[], pack_boot=True, with_package=[], verify_actions=self.root,
                               list_scenarios=True, json=True, manifest=self.jar, port_dir="demo", port_number=25584)
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_checks.verify(self.entries, args), 1)
        case, = json.loads(output.getvalue())["cases"]
        self.assertEqual(case["reason"], "missing native dependencies: storage by demo")
        args.with_package.append("storage")
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_checks.verify(self.entries, args), 0)
        report = json.loads(output.getvalue())
        case, = report["cases"]
        self.assertEqual(case["dependencies"], {"demo": ["storage"], "storage": []})
        command = port_checks.replay(args, report)
        self.assertIn("--pack-boot", command)
        self.assertEqual(command[-2:], ["--with-package", "storage"])
        self.fixture.write_bytes(port_checks.boot_scenario(case["packages"]))
        self.assertEqual(port_checks.packages(self.fixture), {"demo", "storage"})
        self.assertEqual(port_checks.port_server.digest(self.fixture), case["sha256"])
        with self.assertRaisesRegex(ValueError, "native packages"):
            port_checks.boot_scenario(["demo\nstart"])

    def test_packaged_only_is_opt_in_and_preserves_the_selected_cases_and_replay(self):
        self.package("demo")
        argv = [str(self.jar), "--port-dir", str(self.root / "demo"),
                "--verify-actions", str(self.root), "--list-scenarios", "--json"]
        with redirect_stderr(io.StringIO()) as output, self.assertRaises(SystemExit):
            port_batch.main([*argv, "--packaged-assets-only"])
        self.assertIn("--packaged-assets-only requires --pack-boot", output.getvalue())

        argv.append("--pack-boot")
        reports = []
        for extra in ([], ["--packaged-assets-only"]):
            with redirect_stdout(io.StringIO()) as output:
                self.assertEqual(port_batch.main([*argv, *extra]), 0)
            reports.append(json.loads(output.getvalue()))
        default, isolated = reports
        self.assertEqual([r["asset_mode"] for r in reports], ["default-discovery", "packaged-only"])
        self.assertEqual(default["cases"], isolated["cases"])
        self.assertEqual(default["releases"], isolated["releases"])
        args = SimpleNamespace(manifest=self.jar, verify_actions=self.root, port_number=25566)
        self.assertNotIn("--packaged-assets-only", port_checks.replay(args, default))
        self.assertIn("--packaged-assets-only", port_checks.replay(args, isolated))

    def test_pinned_asset_preflight_refuses_unavailable_and_unknown_ancestor_sources(self):
        trial = port_checks.port_trial
        mid = self.root / "run"
        world = mid / "catalog-test"
        world.mkdir(parents=True)
        caches = [p / "cache" for p in (world, mid, self.root)]
        for cache in caches:
            cache.mkdir()
        pinned = caches[2] / "demo-pinned.jar"
        pinned.touch()
        unpinned = caches[1] / "demo-other.JAR"
        unknown = caches[0] / "unknown.jar"
        with patch.object(type(world), "parents", (mid, self.root)), patch.object(Path, "open", side_effect=AssertionError):
            external_pin = trial.pinned_asset_cache_preflight
            self.assertEqual(external_pin(world, [str(pinned)]),
                             dict(status="no unpinned ambient JARs observed", caches=3, pinned_candidates=1))
            pinned.unlink()
            self.assertEqual(external_pin(world, [str(self.jar)])["pinned_candidates"], 0)
            for extra in (unpinned, unknown):
                extra.touch()
            with self.assertRaisesRegex(ValueError, "unpinned or linked"):
                external_pin(world, [str(self.jar)])
            unknown.unlink()
            with self.assertRaisesRegex(ValueError, "unpinned or linked"):
                external_pin(world, [str(self.jar)])
            unpinned.unlink()
            caches[1].rmdir()
            caches[1].touch()
            with self.assertRaisesRegex(ValueError, "linked or not a directory"):
                external_pin(world, [str(self.jar)])
            with self.assertRaisesRegex(ValueError, "requires explicit local JARs"):
                external_pin(world, [])

    def test_pinned_asset_receipt_checks_exact_bytes_again_after_staging(self):
        release = dict(package="demo", jar=str(self.jar), sha256=port_checks.port_server.digest(self.jar))
        receipt = dict(caches=0, pinned_candidates=0)
        self.assertEqual(port_checks.verify_pinned_asset_receipt([release], receipt),
                         dict(receipt, verified_release_sha256={"demo": release["sha256"]}))
        self.assertNotIn("verified_release_sha256", receipt)
        self.jar.write_bytes(b"replacement at the same path")
        with self.assertRaisesRegex(ValueError, "demo: pinned asset JAR changed before launch"):
            port_checks.verify_pinned_asset_receipt([release], receipt)
        self.jar.unlink()
        with self.assertRaisesRegex(ValueError, "demo: pinned asset JAR unavailable before launch"):
            port_checks.verify_pinned_asset_receipt([release], receipt)

    def test_pinned_asset_preflight_mode_keeps_other_modes_and_runs_before_launch(self):
        self.package("demo")
        trial = port_checks.port_trial
        argv = [str(self.jar), "--port-dir", str(self.root / "demo"),
                "--verify-actions", str(self.root), "--list-scenarios", "--json"]
        with redirect_stderr(io.StringIO()) as output, self.assertRaises(SystemExit):
            port_batch.main([*argv, "--pinned-asset-sources-only"])
        self.assertIn("--pinned-asset-sources-only requires --pack-boot", output.getvalue())
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            port_batch.main([*argv, "--pack-boot", "--packaged-assets-only", "--pinned-asset-sources-only"])
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_batch.main([*argv, "--pack-boot", "--pinned-asset-sources-only"]), 0)
        report = json.loads(output.getvalue())
        self.assertEqual(report["asset_mode"], "pinned-sources-preflight")
        args = SimpleNamespace(manifest=self.jar, verify_actions=self.root, port_number=25566)
        self.assertIn("--pinned-asset-sources-only", port_checks.replay(args, report))

        with (patch.object(trial, "ROOT", self.root), patch.object(trial.shutil, "which", return_value="pwsh"),
              patch.object(trial, "binaries", return_value=("server", "bot")),
              patch.dict(os.environ, {"MODDEDMC_PACKAGED_ASSETS_ONLY": "0"}),
              patch.object(trial, "run_script") as launch,
              patch.object(trial, "pinned_asset_cache_preflight", side_effect=ValueError("unpinned candidate")) as guard):
            with self.assertRaisesRegex(ValueError, "unpinned candidate"):
                trial.build_and_run(self.root, [], self.fixture, args, [self.jar],
                                    capture=lambda world: None, pinned_asset_preflight=lambda receipt: None)
            self.assertEqual(guard.call_args.args[0].parent, self.root / "run")
            self.assertEqual(guard.call_args.args[1], [str(self.jar)])
            launch.assert_not_called()

    def test_packaged_only_subprocess_ignores_ambient_jars_but_still_fails_missing_assets(self):
        trial = port_checks.port_trial
        self.enterContext(patch.object(trial, "ROOT", self.root))
        self.enterContext(patch.object(trial.shutil, "which", return_value="pwsh"))
        self.enterContext(patch.object(trial, "binaries", return_value=("server", "bot")))
        self.package("demo")
        package = port_checks.port_server.digest(self.root / "demo.mmc")
        args = SimpleNamespace(scenario=[], pack_boot=True, with_package=[], packaged_assets_only=True,
                               verify_actions=self.root, port_number=25566, no_cache=False)
        report = port_checks.select(self.entries, args)
        report["runtime"] = {"packages": {"demo": package}}
        case, = report["cases"]
        port_checks.preflight(self.entries, self.root, [case])

        def fake(shell, script, params, log, env):
            self.assertEqual(script, "scenario.ps1")
            self.assertIn("-NoCache", params)
            self.assertEqual(env["MODDEDMC_ASSET_JARS"], os.pathsep)
            self.assertEqual(env["MODDEDMC_PACKAGED_ASSETS_ONLY"], "1")
            world = self.root / params[params.index("-RunDir") + 1]
            boot = (f"[mods] SHA256 {package} demo.mmc\n"
                    "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc\n")
            (world / "scenario.log").write_text(boot + port_checks.port_boot_assets.WARNING + "\n" + boot)
            log.write_text(boot * 2)

        ambient = {"MODDEDMC_ASSET_JARS": "unrelated.jar", "MODDEDMC_PACKAGED_ASSETS_ONLY": "0"}
        with patch.dict(os.environ, ambient), patch.object(trial, "run_script", side_effect=fake) as launch:
            port_checks.run(self.root, case, args, report)
            self.assertEqual(os.environ["MODDEDMC_ASSET_JARS"], "unrelated.jar")
            launch.assert_called_once()
        self.assertEqual(case["status"], "failed")
        self.assertIn("some content pack assets are missing", case["first"]["reason"])
        self.assertEqual([b["unexpected"] for b in case["boots"]], [1, 0])

    def test_packaged_only_refuses_reference_jar_and_default_env_is_unchanged(self):
        trial = port_checks.port_trial
        self.enterContext(patch.object(trial, "ROOT", self.root))
        self.enterContext(patch.object(trial.shutil, "which", return_value="pwsh"))
        self.enterContext(patch.object(trial, "binaries", return_value=("server", "bot")))
        args = SimpleNamespace(port_number=25566)
        directory = self.root / "trial"
        directory.mkdir()
        with patch.object(trial, "run_script") as launch:
            with self.assertRaisesRegex(ValueError, "cannot supply release asset JARs"):
                trial.build_and_run(directory, [], self.fixture, args, [self.jar], packaged_assets_only=True)
            launch.assert_not_called()
            with patch.dict(os.environ, {"MODDEDMC_PACKAGED_ASSETS_ONLY": "0"}):
                trial.build_and_run(directory, [], self.fixture, args, [self.jar])
            launch.assert_called_once()
            env = launch.call_args.args[-1]
        self.assertEqual(env["MODDEDMC_PACKAGED_ASSETS_ONLY"], "0")
        self.assertEqual(env["MODDEDMC_ASSET_JARS"], str(self.jar))

    def test_pack_fetch_gate_is_opt_in_and_replayed(self):
        self.package("demo")
        argv = [str(self.jar), "--port-dir", str(self.root / "demo"),
                "--verify-actions", str(self.root), "--list-scenarios", "--json"]
        with redirect_stderr(io.StringIO()) as error, self.assertRaises(SystemExit):
            port_batch.main([*argv, "--require-resource-pack-fetch"])
        self.assertIn("--require-resource-pack-fetch requires --pack-boot", error.getvalue())
        reports = []
        for flags in ([], ["--require-resource-pack-fetch"]):
            with redirect_stdout(io.StringIO()) as output:
                self.assertEqual(port_batch.main([*argv, "--pack-boot", *flags]), 0)
            reports.append(json.loads(output.getvalue()))
        self.assertNotIn("require_resource_pack_fetch", reports[0])
        self.assertTrue(reports[1]["require_resource_pack_fetch"])
        self.assertEqual(reports[0]["cases"], reports[1]["cases"])
        args = SimpleNamespace(manifest=self.jar, verify_actions=self.root, port_number=25566)
        self.assertNotIn("--require-resource-pack-fetch", port_checks.replay(args, reports[0]))
        self.assertIn("--require-resource-pack-fetch", port_checks.replay(args, reports[1]))

    def test_fresh_pack_fetch_receipts_match_each_boot_without_weakening_prior_gates(self):
        log = self.root / "pack-fetch.log"
        package = "a"*64
        alpha, beta = "b"*40, "c"*40
        packages = {"demo": package}

        def stage(served=None, fetch=None, warning=None, exit=0):
            lines = [f"[mods] SHA256 {package} demo.mmc",
                     "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc"]
            for digest in served or ():
                lines.append(f"11:22:33  INFO moddedmc: serving resource pack on port 25565 (SHA-1 {digest})")
            for digest in fetch or ():
                lines.append(f"[bot] fetched content resource pack SHA-1 {digest}")
            if warning:
                lines.append(warning)
            lines.append(f"[scenario] normal-stop exit-code={exit}")
            return "\n".join(lines) + "\n"

        def receipts(second):
            log.write_text(stage([alpha], [alpha]) + second)
            return port_checks.boot_receipts(log)

        both = receipts(stage([beta], [beta]))
        port_checks.audit_boot(both, packages, require_process_exit=True, require_resource_pack_fetch=True)
        self.assertEqual([boot["pack_fetch"]["sha1"] for boot in both], [alpha, beta])
        port_checks.audit_boot(receipts(stage()), packages, require_process_exit=True)
        for second, error in [
            (stage(), "boot 2: missing or ambiguous server"),
            (stage([alpha, beta], [beta]), "boot 2: missing or ambiguous server"),
            (stage([beta]), "boot 2: missing or ambiguous bot"),
            (stage([beta], [beta, beta]), "boot 2: missing or ambiguous bot"),
            (stage([beta], ["short"]), "boot 2: missing or ambiguous bot"),
            (stage([beta], [alpha]), "bot resource pack SHA-1 differs"),
            (stage([beta], [beta], port_checks.port_boot_assets.WARNING), "using a placeholder"),
            (stage([beta], [beta], "WARN Timed out waiting for threads to join for world."), "Timed out waiting"),
            (stage([beta], [beta], exit=1), "server exited with 1"),
        ]:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                port_checks.audit_boot(receipts(second), packages, require_process_exit=True,
                                       require_resource_pack_fetch=True)

    def test_strict_pack_fetch_must_be_after_this_offer_and_before_shutdown(self):
        log = self.root / "pack-fetch-order.log"
        package, digest = "a"*64, "b"*40
        staged = f"[mods] SHA256 {package} demo.mmc\nINFO moddedmc: loaded demo 1.0 from mods/demo.mmc\n"
        offer = f"INFO moddedmc: serving resource pack on port 25565 (SHA-1 {digest})\n"
        fetch = f"[bot] fetched content resource pack SHA-1 {digest}\n"
        stopping = "INFO Stopped accepting incoming connections\n"
        exited = "[scenario] normal-stop exit-code=0\n"
        normal = offer + fetch + stopping + exited
        for second in (normal, fetch + offer + stopping + exited,
                       offer + stopping + fetch + exited, offer + exited + fetch):
            log.write_text(staged + normal + staged + second)
            receipts = port_checks.boot_receipts(log)
            port_checks.audit_boot(receipts, {"demo": package}, require_process_exit=True)
            if second == normal:
                port_checks.audit_boot(receipts, {"demo": package}, require_process_exit=True,
                                       require_resource_pack_fetch=True)
            else:
                with self.assertRaisesRegex(ValueError, "boot 2.*outside the boot's offer/shutdown window"):
                    port_checks.audit_boot(receipts, {"demo": package}, require_process_exit=True,
                                           require_resource_pack_fetch=True)

    def test_boot_audits_both_runs_and_rejects_new_diagnostics(self):
        log = self.root / "server.log"
        expected = {"demo": "a" * 64, "other": "b" * 64}
        staged = [f"[mods] SHA256 {sha.upper()} {name}.mmc" for name, sha in expected.items()]
        loaded = [f"11:22:33  INFO moddedmc: loaded {name} 1.0 from mods/{name}.mmc" for name in expected]
        notice = "11:22:33  WARN Pumpkin is currently under heavy development!"
        world = "11:22:33  WARN No level.dat in world, creating a new world with seed 12345"
        lines = [*staged, *loaded, notice, "[bot] chat: WARN is a word"]

        def check(first, second):
            log.write_text("\n".join(first + second) + "\n", encoding="utf-8-sig")
            boots = port_checks.boot_receipts(log)
            port_checks.audit_boot(boots, expected)
            return boots

        boots = check([*lines, world], lines)
        self.assertEqual([b["loaded"] for b in boots], [["demo", "other"]] * 2)
        self.assertEqual([b["allowed"] for b in boots], [2, 1])
        for diagnostic in ("11:22:33  WARN 19000 custom block states exceed the stock carrier pool",
                           "11:22:33 ERROR failed to load data", notice + " different", world,
                           "WARN new warning", "ERROR Failed to fetch Bedrock OIDC keys: different cause"):
            with self.subTest(diagnostic=diagnostic), self.assertRaisesRegex(ValueError, r"boot 2, line .*:"):
                check(lines, [*lines, diagnostic])
        with self.assertRaisesRegex(ValueError, "boot 1, line"):
            check([*lines, "11:22:33 ERROR data loss"], lines)
        with self.assertRaisesRegex(ValueError, "expected two boots"):
            check(lines, [])
        for incomplete in (lines[1:], [*staged, loaded[0]], [staged[0], *lines],
                           [staged[0].replace("A" * 64, "B" * 64), *lines[1:]]):
            with self.subTest(incomplete=incomplete), self.assertRaisesRegex(ValueError, "boot 2"):
                check(lines, incomplete)

    def test_failed_diagnostics_keep_matching_receipts_for_both_boots(self):
        log = self.root / "server.log"
        expected = {"demo": "a" * 64}
        start = ["[mods] SHA256 " + expected["demo"] + " demo.mmc",
                 "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc"]
        lines = [*start, "11:22:33  WARN using a placeholder", *start,
                 *["11:22:34 ERROR unexpected state"] * 15]
        log.write_text("\n".join(lines))
        boots = port_checks.boot_receipts(log)
        with self.assertRaisesRegex(ValueError, "boot 1, line 3: WARN using a placeholder"):
            port_checks.audit_boot(boots, expected)
        self.assertEqual([b["packages"] for b in boots], [expected, expected])
        self.assertEqual([b["loaded"] for b in boots], [["demo"], ["demo"]])
        self.assertEqual([b["unexpected"] for b in boots], [1, 15])
        self.assertEqual(len(boots[1]["diagnostics"]), 8)
        self.assertEqual(boots[1]["diagnostics"][0]["line"], 6)

    def test_marked_shutdown_counts_are_bounded_and_do_not_allow_warnings(self):
        log = self.root / "server.log"
        expected = {"demo": "a" * 64}
        staged = [f"[mods] SHA256 {expected['demo']} demo.mmc",
                  "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc"]
        begin = "11:22:34  INFO Stopped accepting incoming connections"
        queue = "11:22:34  INFO schedule: waiting for 55 generation tasks to finish"
        timeout = "11:22:35  WARN Timed out waiting for threads to join for world."
        wait = "11:22:36  WARN Still waiting for 49 tasks to complete (waited 1000ms)"
        saved = "11:22:37  INFO Completed save!"
        stopped = "11:22:38  INFO The server has stopped."
        lines = [*staged, queue, "[bot] " + begin, saved, *staged, begin, queue,
                 queue.replace("55", "0"), timeout, *([wait] * 13), saved, stopped, wait]
        log.write_text("\n".join(lines))
        first, second = port_checks.boot_receipts(log)
        self.assertNotIn("shutdown", first)
        self.assertEqual(second["shutdown"], {
            "start_line": 8, "queued_generation_peak": 55, "join_timeouts": 1,
            "first_join_timeout_line": 11, "task_wait_notices": 13, "save_completed_line": 25, "stopped_line": 26,
        })
        self.assertEqual(second["unexpected"], 15)
        self.assertEqual(len(second["diagnostics"]), 8)
        with self.assertRaisesRegex(ValueError, "boot 2, line 11: WARN Timed out"):
            port_checks.audit_boot([first, second], expected)

    def test_shutdown_receipt_tracks_any_world_join_without_copying_path(self):
        boot = {}
        timeout = "WARN Timed out waiting for threads to join for test/with spaces/world_nether."
        port_checks.shutdown_receipt(boot, timeout, 1)
        self.assertNotIn("shutdown", boot)
        port_checks.shutdown_receipt(boot, port_checks.SHUTDOWN_START, 2)
        port_checks.shutdown_receipt(boot, timeout[:-1], 3)
        port_checks.shutdown_receipt(boot, timeout, 4)
        port_checks.shutdown_receipt(boot, timeout.replace("world_nether", "world_end"), 5)
        port_checks.shutdown_receipt(boot, "INFO The server has stopped.", 6)
        port_checks.shutdown_receipt(boot, timeout, 7)
        self.assertEqual(boot["shutdown"]["join_timeouts"], 2)
        self.assertEqual(boot["shutdown"]["first_join_timeout_line"], 4)
        self.assertNotIn("world_nether", json.dumps(boot))

    def test_process_exit_receipt_is_independent_of_server_save_and_stop(self):
        log = self.root / "server.log"
        expected = {"demo": "a" * 64}
        staged = [f"[mods] SHA256 {expected['demo']} demo.mmc",
                  "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc"]
        begin = "11:22:34  INFO Stopped accepting incoming connections"
        saved = "11:22:35  INFO Completed save!"
        stopped = "11:22:36  INFO The server has stopped."
        timeout = "11:22:35  WARN Timed out waiting for threads to join for world."
        zero = "[scenario] normal-stop exit-code=0"

        def receipts(*tail):
            log.write_text("\n".join([*staged, begin, *tail, *staged, begin]))
            return port_checks.boot_receipts(log)

        for markers in [(saved,), (stopped,), (saved, stopped),
                        (saved, stopped, "[bot] " + zero)]:
            with self.subTest(markers=markers):
                self.assertNotIn("process_exit", receipts(*markers)[0])
        clean = receipts(saved, stopped, zero)
        self.assertEqual(clean[0]["process_exit"], {"line": 6, "code": 0})
        self.assertNotIn("process_exit", clean[1])
        port_checks.audit_boot(clean, expected)
        with self.assertRaisesRegex(ValueError, "boot 2: missing normal-stop"):
            port_checks.audit_boot(clean, expected, require_process_exit=True)
        clean[1]["process_exit"] = {"line": 10, "code": 0}
        port_checks.audit_boot(clean, expected, require_process_exit=True)
        with self.assertRaisesRegex(ValueError, "server exited with 7"):
            port_checks.audit_boot(receipts(saved, stopped, zero[:-1] + "7"), expected)
        with self.assertRaisesRegex(ValueError, "Timed out waiting for threads"):
            port_checks.audit_boot(receipts(timeout, saved, stopped, zero), expected)
        with self.assertRaisesRegex(ValueError, "duplicate process-exit receipt"):
            receipts(saved, stopped, zero, zero)
        with self.assertRaisesRegex(ValueError, "malformed process-exit receipt"):
            receipts(saved, stopped, zero + "9" * 11)

    def test_unfinished_shutdown_does_not_claim_a_save_or_infer_queue_size(self):
        boot = {}
        steps = ["INFO Stopped accepting incoming connections",
                 "INFO schedule: waiting for 1000000000 generation tasks to finish",
                 "WARN Still waiting for 2 tasks to complete (waited 1000ms)"]
        for line, message in enumerate(steps, 1):
            port_checks.shutdown_receipt(boot, message, line)
        self.assertEqual(boot["shutdown"], {
            "start_line": 1, "queued_generation_peak": None, "join_timeouts": 0,
            "task_wait_notices": 1, "save_completed_line": None, "stopped_line": None,
        })

    def test_failed_boot_keeps_raw_evidence_after_the_temporary_world_is_removed(self):
        trial = port_checks.port_trial
        self.enterContext(patch.object(trial, "ROOT", self.root))
        self.enterContext(patch.object(trial.shutil, "which", return_value="pwsh"))
        self.enterContext(patch.object(trial, "binaries", return_value=("server", "bot")))
        directory = self.root / "trial"
        directory.mkdir()

        def fail(shell, script, params, *args):
            world = self.root / params[params.index("-RunDir") + 1]
            self.assertIn("-NoCache", params)
            (world / "scenario.log").write_text("12:15:43 ERROR failed registration")
            raise RuntimeError("scenario failure")

        with patch.object(trial, "run_script", side_effect=fail), self.assertRaisesRegex(RuntimeError, "scenario failure"):
            trial.build_and_run(directory, [], self.fixture, SimpleNamespace(port_number=25566), [],
                                reuse=True, capture=lambda _: self.fail("failed trial cannot be a receipt"))
        self.assertEqual((directory / "server.log").read_text(), "12:15:43 ERROR failed registration")
        self.assertEqual(list((self.root / "run").iterdir()), [])

    def test_aborted_pack_boot_retains_partial_receipts_and_original_failure(self):
        self.package("demo")
        paths = port_checks.port_server
        expected = {"demo": paths.digest(self.root / "demo.mmc")}
        args = SimpleNamespace(verify_actions=self.root, no_cache=True, port_number=25566)
        recipe = port_checks.boot_scenario(["demo"])
        report = dict(pack_boot=True, asset_mode="packaged-only", runtime={"packages": expected})

        def fail(directory, *args, **kwargs):
            raw = directory / "server.log"
            raw.write_text(f"[mods] SHA256 {expected['demo']} demo.mmc\n"
                           "11:22:33  INFO moddedmc: loaded demo 1.0 from mods/demo.mmc\n"
                           f"11:22:33  {port_checks.port_boot_assets.WARNING}\n")
            raise RuntimeError("player quit before the restart join")

        row = dict(packages=["demo"], dependencies={"demo": []},
                   sha256=port_checks.hashlib.sha256(recipe).hexdigest())
        with patch.object(port_checks.port_trial, "build_and_run", side_effect=fail):
            port_checks.run(self.root, row, args, report)
        self.assertEqual(row["status"], "failed")
        self.assertEqual(row["first"]["reason"], "player quit before the restart join")
        self.assertEqual(row["boot_evidence"], {"status": "partial", "recorded": 1})
        self.assertEqual(row["server_log_sha256"], paths.digest(self.root / row["directory"] / "server.log"))
        self.assertFalse((self.root / row["directory"] / "mods").exists())
        self.assertEqual(paths.digest(self.root / "demo.mmc"), expected["demo"])
        boot, = row["boots"]
        self.assertEqual((boot["packages"], boot["loaded"], boot["unexpected"]), (expected, ["demo"], 1))
        self.assertEqual(boot["placeholder_refs"]["status"], "unavailable")

    def test_partial_boot_limits_and_bad_receipts_never_invent_a_boot(self):
        log = self.root / "server.log"
        boot = "[mods] SHA256 " + "a" * 64 + " demo.mmc\nINFO expected log boundary\n"
        for raw in ["", "WARN before staging\n", boot * 3]:
            with self.subTest(raw=raw):
                row = {"status": "failed"}
                log.write_text(raw)
                port_checks.retain_partial_boot(row, log)
                self.assertEqual(row["boot_evidence"]["status"], "unavailable")
                self.assertNotIn("boots", row)
                self.assertEqual(row["status"], "failed")
        row = {}
        with patch.object(port_checks, "MAX_PARTIAL_BOOT_LOG", 1):
            port_checks.retain_partial_boot(row, log)
        self.assertIn("review limit", row["boot_evidence"]["reason"])
        self.assertNotIn("server_log_sha256", row)
        self.assertNotIn("boots", row)

    def test_boot_rejects_bad_graphs_and_mislabelled_packages_before_launch(self):
        for deps in (["demo"], ["a", "a"], [None], "a", ["../other"], [f"p{i}" for i in range(33)]):
            self.package("demo", dependencies=deps)
            with self.assertRaisesRegex(ValueError, "invalid native dependencies"):
                port_checks.boot_dependencies(self.root, ["demo"])
        self.package("demo", dependencies=["storage"])
        self.package("storage", dependencies=["demo"])
        with self.assertRaisesRegex(ValueError, "dependency cycle"):
            port_checks.boot_dependencies(self.root, ["demo", "storage"])
        self.package("demo", id="other")
        with self.assertRaisesRegex(ValueError, "named after"):
            port_checks.boot_dependencies(self.root, ["demo"])
        self.package("demo", dependencies=["unselected"])
        args = SimpleNamespace(scenario=[], pack_boot=True, with_package=[], verify_actions=self.root,
                               list_scenarios=False, manifest=self.jar, port_number=25584)
        with patch.object(port_checks.port_trial, "ROOT", self.root), redirect_stdout(io.StringIO()):
            self.assertEqual(port_checks.verify(self.entries, args), 1)
        path, = self.root.glob("cache/port-trials/actions-*/results.json")
        report = json.loads(path.read_text())
        self.assertEqual(report["runtime"], {})
        self.assertEqual(report["cases"][0]["status"], "blocked")
        self.assertEqual(report["status"], "review")

    def test_requested_subject_without_fixture_blocks_only_its_own_selection(self):
        expected = {"demo:cod": {}, "demo:eel": {}}
        examples = {"demo:cod": {"egg": "demo:cod_egg"}}
        release = dict(package="demo")
        report = dict(releases=[release], cases=[dict(status="cached", scenario="feed")],
                      client=[], status="server checks passed")
        self.assertEqual(port_checks.scope(release, expected, examples, [], set()), examples)
        self.assertEqual(release["untested"], ["demo:eel"])
        self.assertEqual(port_checks.outcome(report), "review")
        saved = self.root / "results.json"
        saved.write_text(json.dumps(report))
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_checks.inspect(saved, 1, False), 1)
        self.assertIn("demo:eel", output.getvalue())
        self.assertEqual(json.loads(saved.read_text()), report)
        release["changed"] = ["demo:cod"]
        port_checks.scope(release, expected, examples, [], set())
        self.assertEqual(release["excluded"], ["demo:eel"])
        self.assertEqual(port_checks.outcome(report), "server checks passed")
        matched = set()
        self.assertEqual(port_checks.scope(release, expected, examples, ["*:eel"], matched), {})
        self.assertEqual(matched, {"*:eel"})
        self.assertEqual(release["untested"], ["demo:eel"])
        self.assertEqual(port_checks.outcome(report), "review")

    def test_shared_failure_has_no_inherited_species_and_variants_require_assertions(self):
        cases = {"demo:eel": dict(egg="demo:eel_egg", drag=0.7, sink=0, after_y=1, lava=True)}
        raw = port_motion_checks.scenario("demo", cases)
        steps = port_check_steps.index(raw, "motion", cases)
        log = self.root / "scenario.log"
        position = next(i for i, s in enumerate(steps) if s.get("action") == "lava" and s["phase"] == "check")
        for stop in (position - 1, position):
            log.write_text("".join(f"> {s['text']}\n" for s in steps[:stop+1]) + "  FAIL: timeout\n")
            first = port_checks.first_failure(log, "error", steps=steps)
            self.assertEqual(first["line"], steps[stop]["line"])
            if stop < position:
                self.assertNotIn("species", first)
            else:
                self.assertEqual(first["action"], "lava")
                water, lava = port_check_steps.observations(dict(status="failed", first=first), steps)
                self.assertEqual((water["status"], lava["status"]), ("incomplete", "failed"))
        with self.assertRaisesRegex(ValueError, "missing lava check"):
            port_check_steps.index(raw.replace(b"lava check", b"lava setup"), "motion", cases)

    def test_change_impact_uses_exact_handlers_and_keeps_unmapped_work_visible(self):
        use, other = "demo/Events.use()V", "demo/Events.use(I)V"
        row = dict(port="demo", hooks=[dict(owner="demo/Events", method=k.partition(".")[2]) for k in (use, other)],
                   actions={use: dict(scenarios=["place"])},
                   changes=dict(impact=dict(handlers=[dict(handler=other)])))
        self.assertEqual(port_checks.actions(row, False), {other: None})
        self.assertEqual(port_checks.actions(row, True), {other: None, use: row["actions"][use]})
        row["stale"] = [use + " missing fixture"]
        with self.assertRaisesRegex(ValueError, "missing fixture"):
            port_checks.actions(row, True)

    def test_list_handwritten_checks_keeps_missing_links_visible_without_launching(self):
        self.package("demo")
        self.package("food")
        row = dict(**self.entries[0], sha256="a" * 64,
                   hooks=[dict(owner="demo/Events", method=method) for method in ("use()V", "other()V")],
                   actions={"demo/Events.use()V": dict(scenarios=["place"], client=["demo-screen"])})
        with (patch.object(port_checks.port_hooks, "report", return_value={"releases": [row]}),
              redirect_stdout(io.StringIO()) as output):
            rc = port_batch.main([str(self.jar), "--port-dir", str(self.root / "demo"), "--verify-actions",
                                  str(self.root), "--select", "mechanic:*", "--list-scenarios", "--json"])
        report = json.loads(output.getvalue())
        self.assertEqual(rc, 1)
        self.assertEqual(report["releases"][0]["unlinked"], ["demo/Events.other()V"])
        self.assertEqual(report["client"], ["demo-screen"])
        self.assertEqual(report["cases"][0]["scenario"], "place")
        self.assertEqual(report["cases"][0]["status"], "pending")

    def test_only_named_native_packages_and_explicit_scenarios_are_admitted(self):
        args = SimpleNamespace(scenario=["place", "place"], with_package=["extra"])
        case, = port_checks.select(self.entries, args)["cases"]
        self.assertEqual(case["packages"], ["demo", "extra", "food"])
        for line in ("mods target/mods/*.mmc", "mods ../demo.mmc", "mods target/mods/demo.jar",
                     "mods target/mods/unrelated.mmc", "start"):
            self.fixture.write_text(line)
            with self.assertRaises(ValueError):
                port_checks.select(self.entries, args)
        with self.assertRaisesRegex(ValueError, "invalid scenario"):
            port_checks.fixture("../outside")

    def test_select_exact_resource_mentions_and_shared_steps_inside_subject_scenarios(self):
        shared = self.root / "fixtures/scenario-steps/dock.txt"
        shared.parent.mkdir(parents=True)
        shared.write_text("cmd setblock 1 2 3 demo:door[open=true]\n")
        self.fixture.write_text("mods target/mods/demo.mmc\nsteps dock\n")
        (self.fixture.parent / "other.txt").write_text("mods target/mods/other.mmc\nsteps dock\n")
        (self.fixture.parent / "near.txt").write_text(
            "mods target/mods/demo.mmc\n# demo:door\ncmd give tester demo:door_handle\n"
            "cmd give tester other_demo:door\ncmd give tester demo:door/handle\n")
        for selector in ["id:demo:door", "steps:dock"]:
            args = SimpleNamespace(scenario=[selector], with_package=[])
            case, = port_checks.select(self.entries, args)["cases"]
            self.assertEqual(case["scenario"], "place")
        for selector in ["id:demo:missing", "id:demo:*", "steps:../dock"]:
            with self.assertRaises(ValueError):
                port_checks.discover({selector}, {"demo"})

    def test_discovery_follows_loaded_packages_and_reports_unusable_cases_without_launching(self):
        directory = self.fixture.parent
        (directory / "demo-other.txt").write_text("mods target/mods/other.mmc\n")
        (directory / "draft.notes.txt").write_text("not a scenario\n")
        (directory / "old.txt").write_text("mods cache/previous/demo.mmc\n")
        (directory / "working.txt").write_text("mods target/mods/demo.mmc\n")
        self.package("demo")
        args = SimpleNamespace(scenario=["*", "work*", "working"], with_package=[], verify_actions=self.root,
                               list_scenarios=True, json=True)
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_checks.verify(self.entries, args), 1)
        report = json.loads(output.getvalue())
        self.assertEqual(report["counts"], {"pending": 1, "blocked": 2})
        self.assertEqual([row["scenario"] for row in report["cases"]], ["old", "place", "working"])
        old, missing, ready = report["cases"]
        self.assertIn("cache/previous/demo.mmc", old["reason"])
        self.assertEqual(missing["reason"], "missing packages: food")
        self.assertEqual(ready["packages"], ["demo"])
        ready["status"] = "passed"
        self.assertEqual(port_checks.outcome(report), "review")
        self.assertEqual(port_checks.inputs(dict(report, cases=[old, missing]), args), {})
        args.scenario = ["work*", "demo*"]
        with self.assertRaisesRegex(ValueError, "no subject scenario"):
            port_checks.select(self.entries, args)
        args.scenario = ["../*"]
        with self.assertRaisesRegex(ValueError, "invalid scenario pattern"):
            port_checks.select(self.entries, args)

    def test_retry_reselects_only_unresolved_local_cases_and_rechecks_dependencies(self):
        self.package("demo")
        for name in ("fixed", "later", "old", "cached", "new"):
            (self.fixture.parent / f"{name}.txt").write_text("mods target/mods/demo.mmc\n")
        saved = self.root / "results.json"
        old = dict(status="pending", releases=[dict(package="demo")], replay=["untrusted"],
                   cases=[dict(scenario=name, status=status, packages=["injected"], directory="../stale", sha256="old")
                          for name, status in zip(("fixed", "place", "later", "old", "cached"),
                                                  ("failed", "blocked", "pending", "passed", "cached"))])
        saved.write_text(json.dumps(old))
        command = [str(self.jar), "--port-dir", str(self.root / "demo"), "--verify-actions", str(self.root),
                   "--scenario", "*", "--retry-from", str(saved), "--list-scenarios", "--json"]
        with redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_batch.main(command), 1)
        retry = json.loads(log.getvalue())
        self.assertEqual([r["scenario"] for r in retry["cases"]], ["fixed", "later", "place"])
        fixed, later, place = retry["cases"]
        self.assertEqual(fixed["retry_of"], dict(status="failed", fixture_changed=True))
        self.assertEqual(fixed["packages"], ["demo"])
        self.assertNotIn("directory", fixed)
        self.assertEqual(later["status"], "pending")
        self.assertEqual(place["reason"], "missing packages: food")
        self.assertEqual(retry["retry"]["total"], 5)
        self.assertEqual(json.loads(saved.read_text()), old)
        for name in ("../bad", "unavailable", "later", "*"):
            old["cases"][0]["scenario"] = name
            saved.write_text(json.dumps(old))
            with self.assertRaises(ValueError):
                port_checks.retry_cases(retry, saved)

    def test_terminating_exception_and_runtime_drift_identify_the_cause(self):
        log = self.root / "scenario.log"
        log.write_text("> cmd test\n> await-crash\ncrashed server did not exit\n"
                       "At C:\\pack\\scripts\\scenario.ps1:759 char:72\n+ ... throw\n"
                       "    + FullyQualifiedErrorId : crashed server did not exit\n")
        self.assertEqual(port_checks.first_failure(log, "scenario.ps1 exited with 1"),
                         dict(previous="cmd test", step="await-crash", reason="crashed server did not exit", replies=[]))
        self.fixture.write_text("# two repeated waits\ncmd test\n\n  await-crash\nawait-crash\n")
        step = port_checks.first_failure(log, "error", steps=port_checks.fixture_input(self.fixture)[1])
        self.assertEqual((step["line"], step["source"]), (4, "tests/scenarios/place.txt"))
        before = dict(harness="a", packages={"base": "1", "addon": "2"})
        after = dict(harness="b", packages={"base": "1", "addon": "3"})
        self.assertEqual(port_checks.changed_inputs(before, after), ["scenario.ps1", "addon"])

    def test_cached_or_live_success_needs_the_exact_packages(self):
        log = self.root / "scenario.log"
        played = f"[mods] SHA256 {'A' * 64} demo.mmc\n"
        key = "3" * 64
        for marker, status in [("", "passed"), (f"[scenario] fresh {key}\n", "passed"),
                               (f"[scenario] cached {key} 2026-12-15T00:00:01Z\n", "cached")]:
            log.write_text(marker + played)
            self.assertEqual(port_checks.result(log, {"demo": "a" * 64})["status"], status)
            with self.assertRaisesRegex(ValueError, "staged inputs"):
                port_checks.result(log, {"demo": "b" * 64})
        log.write_text("> cmd fill area\n> await 5 Successfully filled\n  observed: That position is not loaded\n"
                       "  FAIL: no line matches /filled/\n"
                       "> cmd other\n  FAIL: another error\n")
        self.assertEqual(port_checks.first_failure(log, "error"),
                         dict(previous="cmd fill area", step="await 5 Successfully filled",
                              reason="FAIL: no line matches /filled/", replies=["That position is not loaded"]))
        log.write_text('> cmd summon minecraft:pig ~ ~ ~ {data:{moddedmc:{mob:"demo:slug"}}}\n'
                       '> cmd item replace entity keeper hotbar.0 with minecraft:carrot 2\n  FAIL: wrong count\n')
        self.assertEqual(port_checks.first_failure(log, "error", {"demo:slug": {}})["species"], "demo:slug")
        log.write_text('> cmd summon minecraft:pig ~ ~ ~ {data:{moddedmc:{mob:"demo:slug"}}}\n'
                       '> await-cmd 5 goals demo:fish .* && moddedmc goals demo:fish\n  FAIL: no target\n')
        failure = port_checks.first_failure(log, "error", {"demo:slug": {}, "demo:fish": {}})
        self.assertEqual(failure["species"], "demo:fish")
        log.write_text('> cmd summon demo:fish ~ ~ ~\n> cmd summon minecraft:cod ~ ~ ~\n  FAIL: no decoy\n')
        self.assertEqual(port_checks.first_failure(log, "error", {"demo:fish": {}})["species"], "demo:fish")
        log.write_text('> cmd summon demo:fish ~ ~ ~\n'
                       '> await-cmd 5 ok && execute if entity @e[type=demo:small/slug]\n  FAIL: no child\n')
        self.assertEqual(port_checks.first_failure(log, "error", {"demo:fish": {}, "demo:small/slug": {}})["species"],
                         "demo:small/slug")
