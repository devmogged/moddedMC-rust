"""Tests for fast preflight, disabled prebuild artifact caching, pipelining, queue metrics, lane policy, and sweep."""

import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
import zipfile
from unittest import mock

import pack_mod
import port_lanes
import port_preflight
import port_queue
import port_sweep
import run_port_tests


class ThroughputPreflightAndPipelineTests(unittest.TestCase):
    def test_public_source_preflight_reads_original_bytes_and_provisions_only_missing(self):
        from test_port_fast_tooling import PackModTests
        PackModTests()._with_isolated_git_fixture(self._exercise_public_source_preflight)

    def _exercise_public_source_preflight(self, root):
        from contextlib import redirect_stderr, redirect_stdout
        import io
        import subprocess
        import modal_proxy

        def git(*args, raw=None):
            return subprocess.run(["git", *args], cwd=root, input=raw, check=True,
                                  capture_output=True).stdout

        git("init", "-b", "main")
        git("config", "user.name", "Source fixture")
        git("config", "user.email", "source@example.invalid")
        git("config", "core.autocrlf", "false")
        git("commit", "--allow-empty", "-m", "independent local base")
        base = git("rev-parse", "HEAD").decode("ascii").strip()
        files = {
            "docs/MECHANICS.md": b"- [ ] selected test\n",
            "mods/demo/src/lib.rs": b"pub fn test() {}\n",
            "tests/client/paid.txt": b"start\nstop\n",
            "tests/fixtures/demo/datapack/pack.mcmeta": b'{"pack":{"description":"reviewed","min_format":[129,0],"max_format":129}}\n',
            "tests/scenarios/paid.txt": b"start\nstop\n",
        }
        for path, body in files.items():
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(body)
        git("add", ".")
        git("commit", "-m", "exact reviewed donor")
        head, tree = (git("rev-parse", value).decode("ascii").strip() for value in ("HEAD", "HEAD^{tree}"))
        rows = [
            dict(path=path, mode="100644", git_blob=git("rev-parse", f"{head}:{path}").decode("ascii").strip(),
                 bytes=len(body), sha256=hashlib.sha256(body).hexdigest())
            for path, body in sorted(files.items())
        ]
        plan = dict(version=1, repo="devmogged/moddedMC-rust", head=head, rootTree=tree, rows=rows)
        # Shared bytes in two different selected paths are only one Git object.
        by_path = {row["path"]: row for row in rows}
        self.assertEqual(by_path["tests/client/paid.txt"]["git_blob"], by_path["tests/scenarios/paid.txt"]["git_blob"])
        # The reviewed literal nested pack.mcmeta is ordinary source metadata,
        # not permission for arbitrary .mcmeta, media, or hidden paths.
        for invalid in ("tests/fixtures/demo/datapack/not-pack.mcmeta",
                        "tests/fixtures/demo/datapack/pack.mcmeta.ogg",
                        "tests/fixtures/.hidden/pack.mcmeta", "tests/fixtures/pack.mcmeta",
                        "tests/client/pack.mcmeta"):
            wrong = dict(plan, rows=[{**by_path["tests/fixtures/demo/datapack/pack.mcmeta"], "path": invalid}])
            with self.assertRaisesRegex(ValueError, "unsafe or unordered"):
                port_preflight._public_source_rows(wrong)
        # The reviewed donor is not the current local checkout or ref.
        git("checkout", "--detach", base)
        git("update-ref", "refs/heads/main", base, head)
        fixture = root / "mods/demo/src/lib.rs"
        fixture.parent.mkdir(parents=True, exist_ok=True)
        fixture.write_bytes(b"unrelated dirty worktree body\n")
        refs = git("for-each-ref", "--format=%(refname) %(objectname)")
        index = (root / ".git/index").read_bytes()
        with mock.patch.object(modal_proxy, "_verify_public_git") as public, \
                mock.patch.object(port_preflight, "_public_source_fetch") as fetch:
            report = port_preflight.preflight_public_source(root, plan)
            self.assertTrue(report["ok"])
            self.assertEqual(report["verified_rows"], 5)
            public.assert_not_called()
            fetch.assert_not_called()
            wrong = json.loads(json.dumps(plan))
            wrong["rows"][1]["sha256"] = "a" * 64
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                port_preflight.preflight_public_source(root, wrong, provision=True)
            wrong["rows"][1].update(git_blob=rows[0]["git_blob"], bytes=rows[0]["bytes"],
                                    sha256=rows[0]["sha256"])
            with self.assertRaisesRegex(ValueError, "membership mismatch"):
                port_preflight.preflight_public_source(root, wrong, provision=True)
            for bad in ("cache/private.txt", "mods/demo/src/../lib.rs", "mods/demo/src/music.ogg"):
                wrong = json.loads(json.dumps(plan))
                wrong["rows"][1]["path"] = bad
                with self.assertRaisesRegex(ValueError, "unsafe or unordered"):
                    port_preflight.preflight_public_source(root, wrong, provision=True)
            public.assert_not_called()
            fetch.assert_not_called()

        # Deliberately remove only two loose objects from this disposable
        # fixture, then emulate a provider-free exact fetch by restoring them.
        selected_text = by_path["tests/client/paid.txt"]
        selected_pack = by_path["tests/fixtures/demo/datapack/pack.mcmeta"]
        blob, pack_blob = selected_text["git_blob"], selected_pack["git_blob"]
        missing = sorted({blob, pack_blob})
        self.assertEqual(len(missing), 2)
        bodies = {head: ("commit", git("cat-file", "commit", head)),
                  blob: ("blob", files[selected_text["path"]]),
                  pack_blob: ("blob", files[selected_pack["path"]])}
        for oid in missing:
            (root / ".git/objects" / oid[:2] / oid[2:]).unlink()
        with mock.patch.object(modal_proxy, "_verify_public_git") as public, \
                mock.patch.object(port_preflight, "_public_source_fetch") as fetch:
            report = port_preflight.preflight_public_source(root, plan)
            self.assertFalse(report["ok"])
            self.assertFalse(report["missing_commit"])
            self.assertEqual(report["missing_blobs"], missing)
            self.assertEqual(report["verified_rows"], 2)
            (root / ".git/objects" / head[:2] / head[2:]).unlink()
            report = port_preflight.preflight_public_source(root, plan)
            self.assertFalse(report["ok"])
            self.assertTrue(report["missing_commit"])
            self.assertIsNone(report["missing_blobs"])
            public.assert_not_called()
            fetch.assert_not_called()
        with mock.patch.object(modal_proxy, "_verify_public_git", side_effect=ValueError("public proof refused")), \
                mock.patch.object(port_preflight, "_public_source_fetch") as fetch:
            with self.assertRaisesRegex(ValueError, "public proof refused"):
                port_preflight.preflight_public_source(root, plan, provision=True)
            fetch.assert_not_called()
        calls = []

        def restore(selected_root, oids, *, commit):
            self.assertEqual(selected_root, root)
            calls.append((oids.copy(), commit))
            for oid in oids:
                kind, body = bodies[oid]
                self.assertEqual(git("hash-object", "-t", kind, "-w", "--stdin", raw=body).strip(),
                                 oid.encode("ascii"))

        with mock.patch.object(modal_proxy, "_verify_public_git") as public, \
                mock.patch.object(port_preflight, "_public_source_fetch", side_effect=restore):
            report = port_preflight.preflight_public_source(root, plan, provision=True)
            public.assert_called_once_with(plan)
        self.assertEqual(calls, [([head], True), (missing, False)])
        self.assertEqual(report["fetched_blobs"], missing)
        self.assertTrue(report["fetched_commit"])
        self.assertEqual(report["verified_rows"], 5)
        self.assertTrue(report["ok"])
        with mock.patch.object(modal_proxy, "_verify_public_git") as public, \
                mock.patch.object(port_preflight, "_public_source_fetch") as fetch:
            report = port_preflight.preflight_public_source(root, plan, provision=True)
            self.assertTrue(report["ok"])
            self.assertFalse(report["fetched_commit"])
            self.assertEqual(report["fetched_blobs"], [])
            public.assert_not_called()
            fetch.assert_not_called()
        self.assertEqual(git("for-each-ref", "--format=%(refname) %(objectname)"), refs)
        self.assertEqual((root / ".git/index").read_bytes(), index)
        self.assertEqual(fixture.read_bytes(), b"unrelated dirty worktree body\n")

        path = root.parent / "source-plan.json"
        source = json.dumps(plan).encode("utf-8")
        path.write_bytes(source)
        with redirect_stdout(io.StringIO()) as out:
            result = port_preflight.main([str(path), "--root", str(root),
                                          "--public-source-plan-sha256", hashlib.sha256(source).hexdigest()])
        self.assertEqual(result, 0)
        self.assertEqual(json.loads(out.getvalue())["verified_rows"], 5)
        with redirect_stdout(io.StringIO()) as out:
            result = port_preflight.main([str(path), "--root", str(root),
                                          "--public-source-plan-sha256", "0" * 64,
                                          "--provision-public-source"])
        self.assertEqual(result, 1)
        self.assertIn("unreviewed or changed plan", json.loads(out.getvalue())["error"])
        with mock.patch.object(modal_proxy, "_verify_public_git") as public, \
                mock.patch.object(port_preflight, "_public_source_fetch") as fetch, \
                redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit) as raised:
            port_preflight.main([str(path), "--root", str(root),
                                 "--public-source-plan-sha256", hashlib.sha256(source).hexdigest(), "--pr"])
        self.assertEqual(raised.exception.code, 2)
        self.assertIn("unrecognized arguments: --pr", err.getvalue())
        public.assert_not_called()
        fetch.assert_not_called()

    def test_public_source_headers_handle_only_exact_missing_promisor_suffix(self):
        import subprocess
        import port_delta

        first, missing, last = (char * 40 for char in "abc")
        warning = b"warning: lazy fetching disabled; some objects may not be available\n"
        fatal = ("fatal: could not fetch " + missing + " from promisor remote\n").encode("ascii")
        replies = [
            subprocess.CompletedProcess([], 128, (first + " blob 1\n").encode("ascii"), warning + fatal),
            subprocess.CompletedProcess([], 0, (last + " blob 2\n").encode("ascii"), b""),
        ]
        with mock.patch.object(port_delta, "_public_git", side_effect=replies) as git:
            self.assertEqual(port_preflight._public_source_headers(Path("."), [last, first, missing]),
                             {first: ("blob", 1), missing: None, last: ("blob", 2)})
        self.assertEqual([call.kwargs["input_bytes"] for call in git.call_args_list],
                         [(first + "\n" + missing + "\n" + last + "\n").encode("ascii"),
                          (last + "\n").encode("ascii")])
        bad = subprocess.CompletedProcess([], 128, b"", warning + fatal)
        with mock.patch.object(port_delta, "_public_git", return_value=bad):
            with self.assertRaisesRegex(ValueError, "unreadable"):
                port_preflight._public_source_headers(Path("."), [first, missing])

        # Real Git 2.43 no-lazy promisor behavior: rc=0 plus one canonical
        # complete missing row (including a donor commit that is not local).
        missing_line = (missing + " missing\n").encode("ascii")
        complete = (first + " blob 1\n").encode("ascii") + missing_line + (last + " blob 2\n").encode("ascii")
        for selected, raw, expected in (([missing], missing_line, {missing: None}),
                                        ([last, first, missing], complete,
                                         {first: ("blob", 1), missing: None, last: ("blob", 2)})):
            with mock.patch.object(port_delta, "_public_git", return_value=subprocess.CompletedProcess([], 0, raw, warning)) as git:
                self.assertEqual(port_preflight._public_source_headers(Path("."), selected), expected)
                git.assert_called_once()
                self.assertEqual(git.call_args.kwargs["input_bytes"], ("\n".join(sorted(selected)) + "\n").encode("ascii"))
        invalid = (
            ([first, missing], missing_line, warning),  # wrong or incomplete selected rows
            ([missing, last], missing_line, warning),   # missing suffix
            ([missing, last], missing_line + missing_line, warning),  # duplicate row
            ([first], (first + " blob 1\n").encode("ascii"), warning),  # no absent OID
            ([missing], missing_line.replace(b"\n", b"\r\n"), warning),  # not canonical new shape
            ([missing], missing_line, warning + b"unexpected\n"),
            ([missing], missing_line, warning + warning),
            ([missing], missing_line, warning.rstrip(b"\n")),
        )
        for selected, raw, stderr in invalid:
            with self.subTest(selected=selected, raw=raw, stderr=stderr), \
                    mock.patch.object(port_delta, "_public_git", return_value=subprocess.CompletedProcess([], 0, raw, stderr)) as git:
                with self.assertRaises(ValueError):
                    port_preflight._public_source_headers(Path("."), selected)
                git.assert_called_once()
        # Do not let a prior rc=128 miss justify the warning in another call.
        replies = [subprocess.CompletedProcess([], 128, (first + " blob 1\n").encode("ascii"), warning + fatal),
                   subprocess.CompletedProcess([], 0, (last + " blob 2\n").encode("ascii"), warning)]
        with mock.patch.object(port_delta, "_public_git", side_effect=replies):
            with self.assertRaisesRegex(ValueError, "incomplete selected public Git object headers"):
                port_preflight._public_source_headers(Path("."), [first, missing, last])

    def test_public_source_fetch_is_explicit_canonical_and_bounded(self):
        import subprocess
        import port_delta

        origin = b"https://github.com/devmogged/moddedMC-rust.git\n"
        config = {
            ("config", "--get-all", "remote.origin.url"): origin,
            ("remote", "get-url", "--all", "origin"): origin,
            ("config", "--get-all", "remote.origin.promisor"): b"true\n",
            ("config", "--get-all", "remote.origin.partialclonefilter"): b"blob:none\n",
            ("rev-parse", "--is-shallow-repository"): b"true\n",
        }

        def read(root, *args):
            if args[:3] == ("config", "--name-only", "--get-regexp"):
                if args[-1] == r"^remote\.origin\.":
                    return subprocess.CompletedProcess([], 0, b"remote.origin.url\nremote.origin.promisor\n", b"")
                return subprocess.CompletedProcess([], 1, b"", b"")
            return subprocess.CompletedProcess([], 0, config[args], b"")

        first, second = "a" * 40, "b" * 40
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            common = root / ".git"
            (common / "objects/pack").mkdir(parents=True)
            common.joinpath("config").write_bytes(b"")
            common.joinpath("shallow").write_bytes(b"")
            for flag in ("--git-dir", "--git-common-dir"):
                config[("rev-parse", "--path-format=absolute", flag)] = (str(common) + "\n").encode("utf-8")
            self._exercise_public_source_fetch(root, read, config, first, second)

    def _exercise_public_source_fetch(self, root, read, config, first, second):
        import subprocess
        import port_delta
        with mock.patch.object(port_delta, "_public_git", side_effect=read), \
                mock.patch.dict(os.environ, {"GIT_CONFIG_COUNT": "9", "GITHUB_TOKEN": "inert",
                                              "MODAL_TOKEN_SECRET": "inert", "HTTPS_PROXY": "inert"}), \
                mock.patch.object(port_preflight.subprocess, "run",
                                  return_value=subprocess.CompletedProcess([], 0, b"", b"")) as run:
            port_preflight._public_source_fetch(root, [first], commit=True)
            port_preflight._public_source_fetch(root, [first, second], commit=False)
            self.assertEqual(run.call_count, 2)
            for call, oids in zip(run.call_args_list, ([first], [first, second])):
                command = call.args[0]
                self.assertEqual(command[-(len(oids) + 1):], ["origin", *oids])
                self.assertIn("--filter=blob:none", command)
                self.assertIn("--refmap=", command)
                self.assertIn("--no-tags", command)
                self.assertIn("--no-prune", command)
                self.assertIn("--no-prune-tags", command)
                self.assertIn("--no-write-fetch-head", command)
                self.assertIn("--recurse-submodules=no", command)
                self.assertIn("--no-auto-maintenance", command)
                self.assertEqual("--depth=1" in command, len(oids) == 1)
                self.assertEqual(call.kwargs["timeout"], 90)
                env = call.kwargs["env"]
                self.assertEqual(env["GIT_ALLOW_PROTOCOL"], "https")
                self.assertEqual(env["GIT_TERMINAL_PROMPT"], "0")
                self.assertFalse({"GIT_CONFIG_COUNT", "GITHUB_TOKEN", "MODAL_TOKEN_SECRET", "HTTPS_PROXY"} & env.keys())
            config[("remote", "get-url", "--all", "origin")] = b"https://example.invalid/mirror.git\n"
            with self.assertRaisesRegex(ValueError, "canonical"):
                port_preflight._public_source_fetch(root, [first], commit=False)
            self.assertEqual(run.call_count, 2)

            def unsafe(root, *args):
                if args[:3] == ("config", "--name-only", "--get-regexp") and args[-1] != r"^remote\.origin\.":
                    return subprocess.CompletedProcess([], 0, b"http.sslverify\n", b"")
                return read(root, *args)

            with mock.patch.object(port_delta, "_public_git", side_effect=unsafe):
                with self.assertRaisesRegex(ValueError, "ambiguous"):
                    port_preflight._public_source_fetch(root, [first], commit=False)
            self.assertEqual(run.call_count, 2)

    def test_original_stock_controls_refuse_old_donor_and_verify_coherent_reviewed_cofit(self):
        from test_port_fast_tooling import PackModTests
        PackModTests()._with_isolated_git_fixture(self._exercise_original_stock_controls)

    def _exercise_original_stock_controls(self, root):
        from contextlib import redirect_stdout
        import io
        import subprocess

        def git(*args):
            return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True).stdout

        def write(path, body):
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(body)

        def commit(message):
            git("add", ".")
            git("commit", "-m", message)
            return git("rev-parse", "HEAD").decode("ascii").strip()

        git("init", "-b", "main")
        git("config", "user.name", "Stock source fixture")
        git("config", "user.email", "stock-source@example.invalid")
        git("config", "core.autocrlf", "false")
        git("remote", "add", "origin", "https://github.com/devmogged/moddedMC-rust.git")
        # Model the actual two old launcher controls and the otherwise
        # identical port_batch that delegated to an old parser. The older
        # unrelated scanner is intentionally retained in the reviewed cofit,
        # not replaced with a speculative latest version.
        batch = (b"import hashlib\n"
                 b"def main(argv=None):\n"
                 b"    if argv[:1] == ['--prepare-stock']:\n"
                 b"        from importer_cohort import prepare_stock\n"
                 b"        return prepare_stock(argv[1:])\n"
                 b"    if argv[:1] == ['--run-cohort']:\n"
                 b"        from importer_cohort import main as cohort\n"
                 b"        return cohort(argv[1:])\n")
        old_parser = b"import stock_dep\n\ndef prepare_stock(argv):\n    pass\n"
        literals = "".join(name + " = " + repr(getattr(port_preflight.cohort, name)) + "\n" for name in (
            "PF_EMI_MIRROR_SHA256", "PF_EMI_MIRROR_VARS", "ORIGINAL_MINECRAFT_METADATA_SHA256",
            "ORIGINAL_MINECRAFT_METADATA_ENV", "ORIGINAL_MINECRAFT_METADATA_PATH")).encode("ascii")
        parser = literals + (b"import stock_dep\nfrom pathlib import Path\n"
                  b"def prepare_stock(argv):\n"
                  b"    parser.add_argument('--pf-emi-mirror', type=Path, default=None)\n"
                  b"    parser.add_argument('--original-minecraft-metadata', action='store_true')\n"
                  b"    try:\n"
                  b"        if args.pf_emi_mirror is not None:\n"
                  b"            rig['pf_emi_mirror'] = dict(path=str(args.pf_emi_mirror.absolute()), sha256=PF_EMI_MIRROR_SHA256)\n"
                  b"        if args.original_minecraft_metadata:\n"
                  b"            rig['original_minecraft_metadata_sha256'] = ORIGINAL_MINECRAFT_METADATA_SHA256\n"
                  b"    except ValueError:\n"
                  b"        pass\n")
        controls = {"scripts/client.ps1": b"original launcher\n",
                    "scripts/client-companion-artifact.ps1": b"original artifact helper\n",
                    "companion/build.gradle": b"original immutable metadata selector\n"}
        launchers = ("scripts/client.ps1", "scripts/client-companion-artifact.ps1")
        for path, body in controls.items():
            write(path, b"old launcher control\n" if path in launchers else body)
        write("scripts/port_batch.py", batch)
        write("scripts/importer_cohort.py", old_parser)
        write("scripts/port_prune.py", b"# ordinary Stock cleanup\n")
        write("scripts/stock_dep.py", b"import stock_leaf\n")
        write("scripts/stock_leaf.py", b"raise RuntimeError('must never import old worktree code')\n")
        write("scripts/dormant_scanner.py", b"# old unrelated scanner\n")
        write("mods/demo/src/lib.rs", b"pub fn independent_product() {}\n")
        old = commit("old source controls")
        for path, body in controls.items():
            write(path, body)
        two = commit("two exact launcher controls")
        write("scripts/importer_cohort.py", parser)
        reviewed = commit("third exact delegated parser control")
        pins = {path: (len(body), hashlib.sha256(body).hexdigest()) for path, body in controls.items()}

        def preflight(reference=reviewed):
            return port_preflight.preflight_stock_controls(root, reference)

        with (mock.patch.object(port_preflight.cohort.port_stock_inputs, "_RUNTIME_PROOF_CONTROLS", pins),
              mock.patch.object(port_preflight, "_public_source_fetch", side_effect=AssertionError("no source fetch")) as fetch):
            git("checkout", "--detach", old)
            old_report = preflight()
            self.assertFalse(old_report["ok"])
            self.assertEqual({row["path"] for row in old_report["issues"]},
                             {*launchers, "scripts/importer_cohort.py"})
            self.assertFalse(old_report["runtime_ready"])
            git("checkout", "--detach", two)
            self.assertEqual([row["path"] for row in preflight()["issues"]], ["scripts/importer_cohort.py"])
            with self.assertRaisesRegex(ValueError, "missing or ambiguous exact Stock preparation option"):
                preflight(two)
            git("checkout", "--detach", reviewed)
            report = preflight()
            self.assertTrue(report["ok"])
            self.assertEqual(report["stock_control_revision"], reviewed)
            self.assertEqual(report["required_flags"], ["--pf-emi-mirror", "--original-minecraft-metadata"])
            self.assertEqual(report["startup_modules"], 5)
            self.assertFalse(report["runtime_ready"])
            self.assertEqual(report["gameplay"], "not_run")
            stream = io.StringIO()
            with redirect_stdout(stream):
                self.assertEqual(port_preflight.main(["--stock-controls", "--root", str(root),
                                                     "--stock-control-revision", reviewed]), 0)
            self.assertEqual(json.loads(stream.getvalue())["issues"], [])
            write("scripts/importer_cohort.py", parser.replace(
                port_preflight.cohort.PF_EMI_MIRROR_SHA256.encode("ascii"), b"0" * 64))
            wrong_pin = commit("wrong literal PF pin despite correct parser flag")
            with self.assertRaisesRegex(ValueError, "changed literal Stock runtime pin/context: PF_EMI_MIRROR_SHA256"):
                preflight(wrong_pin)
            git("checkout", "--detach", reviewed)
            write("scripts/port_batch.py", batch.replace(b"return cohort(argv[1:])", b"return cohort(argv)"))
            wrong_run = commit("wrong delegated run")
            with self.assertRaisesRegex(ValueError, "Stock preparation/run delegation"):
                preflight(wrong_run)
            git("checkout", "--detach", reviewed)

            # Unrelated source outside the selected startup closure does
            # not force a broad tools graft or invalidate the reviewed cofit.
            write("scripts/dormant_scanner.py", b"# newer unrelated scanner\n")
            unrelated = commit("unrelated scanner change")
            self.assertTrue(preflight()["ok"])
            self.assertNotEqual(unrelated, reviewed)
            # An unreviewed change to an actual recursively imported
            # dependency cannot borrow the reference pin.
            write("scripts/stock_leaf.py", b"raise RuntimeError('changed transitive dependency')\n")
            changed = commit("changed dependency")
            self.assertEqual([row["path"] for row in preflight()["issues"]], ["scripts/stock_leaf.py"])
            git("checkout", "--detach", reviewed)
            git("update-index", "--assume-unchanged", "scripts/stock_leaf.py")
            self.assertIn("index", preflight()["issues"][0]["reason"])
            git("update-index", "--no-assume-unchanged", "scripts/stock_leaf.py")
            write("scripts/stock_leaf.py", b"assert False, 'changed working bytes'\n")
            self.assertIn("working control bytes", preflight()["issues"][0]["reason"])
            git("checkout", "--", "scripts/stock_leaf.py")
            leaf = root / "scripts/stock_leaf.py"
            leaf.unlink()
            try:
                leaf.symlink_to(root / "scripts/stock_dep.py")
            except OSError:  # Windows may deny symlink creation in the test fixture.
                pass
            else:
                self.assertIn("linked", preflight()["issues"][0]["reason"])
                leaf.unlink()
            git("checkout", "--", "scripts/stock_leaf.py")
            write("scripts/hashlib.py", b"raise RuntimeError('untracked import shadow')\n")
            self.assertEqual(preflight()["issues"], [{"path": "scripts/hashlib.py",
                             "reason": "unexpected local Stock import shadow"}])
            (root / "scripts/hashlib.py").unlink()
            self.assertTrue(preflight()["ok"])
            fetch.assert_not_called()
            self.assertNotEqual(changed, reviewed)

    def test_shipped_original_stock_delegation_and_runtime_controls_are_exact(self):
        import ast
        from port_stock_inputs import _RUNTIME_PROOF_CONTROLS
        scripts = Path(port_preflight.__file__).resolve().parent
        trees = [ast.parse((scripts / name).read_bytes(), filename=name)
                 for name in ("port_batch.py", "importer_cohort.py")]
        port_preflight._stock_control_contract(*trees)
        self.assertIn("port_stock_inputs", port_preflight._stock_control_imports(trees[1]))
        self.assertIn("native_batch", port_preflight._stock_control_imports(trees[1]))
        present = {}
        for path, expected in _RUNTIME_PROOF_CONTROLS.items():
            target = scripts.parent / path
            if target.is_file():
                raw = target.read_bytes()
                self.assertEqual((len(raw), hashlib.sha256(raw).hexdigest()), expected, path)
                present[path] = expected
        self.assertTrue({"scripts/client.ps1", "scripts/client-companion-artifact.ps1",
                         "scripts/prepare-stock-companion.ps1"} <= present.keys())
        # The protected Scripts CI deliberately omits Companion/Testkit from
        # its sparse checkout. Exercise its genuine current script import
        # closure with the present control subset (test fixture only), then
        # independently require the unmodified full production gate to fail
        # closed for exactly the omitted controls. No lazy fetch or CI
        # checkout expansion. A full checkout must pass the full gate.
        if os.environ.get("GITHUB_ACTIONS") == "true":
            import subprocess
            head = subprocess.check_output(["git", "-C", str(scripts.parent), "rev-parse", "HEAD"]).decode("ascii").strip()
            omitted = set(_RUNTIME_PROOF_CONTROLS) - present.keys()
            with mock.patch.object(port_preflight, "_public_source_fetch",
                                   side_effect=AssertionError("no source fetch")) as fetch:
                if omitted:
                    with mock.patch.object(port_preflight.cohort.port_stock_inputs, "_RUNTIME_PROOF_CONTROLS", present):
                        current = port_preflight.preflight_stock_controls(scripts.parent, head)
                    self.assertTrue(current["ok"], current)
                    self.assertFalse(current["runtime_ready"])
                try:
                    report = port_preflight.preflight_stock_controls(scripts.parent, head)
                except ValueError as exc:
                    prefix = "missing or oversized local reviewed Stock control object: "
                    self.assertTrue(str(exc).startswith(prefix), str(exc))
                    self.assertIn(str(exc)[len(prefix):], omitted)
                else:
                    self.assertEqual(report["ok"], not omitted, report)
                    self.assertEqual({row["path"] for row in report["issues"]}, omitted)
                    self.assertFalse(report["runtime_ready"])
                fetch.assert_not_called()

    def test_fast_preflight_catches_bad_native_and_stock_fixtures_under_2s(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "tests" / "scenarios").mkdir(parents=True)
            (root / "tests" / "client").mkdir(parents=True)

            # Bad native fixture: impossible item replace entity matcher + bad 3-int UUID.
            bad_native = root / "tests" / "scenarios" / "bad-native.txt"
            bad_native.write_text(
                "mods target/mods/demo.mmc\n"
                "start\n"
                r"await-cmd 5 following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+\]$ && data get entity @e[limit=1] UUID" + "\n"
                "await-cmd 5 ^Replaced a slot on Bot1$ && item replace entity Bot1 hotbar.0 with minecraft:stone\n"
                "stop\n",
                encoding="utf-8",
            )
            t0 = time.monotonic()
            native_issues = port_preflight.preflight_native_scenario(bad_native, root=root, packages={"demo.mmc": "a" * 64})
            dt = time.monotonic() - t0
            self.assertLess(dt, 2.0)
            self.assertGreaterEqual(len(native_issues), 2)
            self.assertTrue(any("UUID" in i["error"] for i in native_issues))
            self.assertTrue(any("item replace entity" in i["error"] for i in native_issues))
            self.assertTrue(any(i.get("line") == 3 and "UUID" in i["error"] for i in native_issues))
            self.assertTrue(any(i.get("line") == 4 and "item replace entity" in i["error"] for i in native_issues))

            # The supplemental literal checks must not depend on which
            # impossible assertion the full fail-fast reader encounters first.
            original = bad_native.read_text(encoding="utf-8").splitlines()
            original[2], original[3] = original[3], original[2]
            bad_native.write_text("\n".join(original) + "\n", encoding="utf-8")
            reversed_issues = port_preflight.preflight_native_scenario(
                bad_native, root=root, packages={"demo.mmc": "a" * 64})
            self.assertTrue(any(i.get("line") == 3 and "item replace entity" in i["error"]
                                for i in reversed_issues))
            self.assertTrue(any(i.get("line") == 4 and "UUID" in i["error"] for i in reversed_issues))
            errors = [i["error"] for i in reversed_issues]
            self.assertEqual(len(errors), len(set(errors)))

            # Both exact corrected matcher shapes remain admissible.
            good_feedback = root / "tests" / "scenarios" / "good-feedback.txt"
            good_feedback.write_text(
                "mods target/mods/demo.mmc\nstart\n"
                r"await-cmd 5 following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\]$ && data get entity @e[limit=1] UUID" + "\n"
                r"await-cmd 5 ^Replaced a slot on Bot1 with \[Stone\]$ && item replace entity Bot1 hotbar.0 with minecraft:stone" + "\n"
                "stop\n",
                encoding="utf-8",
            )
            self.assertEqual(port_preflight.preflight_native_scenario(
                good_feedback, root=root, packages={"demo.mmc": "a" * 64}), [])

            # Bad stock fixture: bare-integer cmd tp contradicting immediate wait_position + duplicate screenshot.
            bad_stock = root / "tests" / "client" / "bad-stock.txt"
            bad_stock.write_text(
                "# packages: demo.mmc\n"
                "start\n"
                "client join\n"
                "cmd tp TestClient 10 64 20\n"
                'client wait_position {"pos": [10, 64, 20], "tolerance": 0.1}\n'
                'client screenshot {"name": "view"}\n'
                'client screenshot {"name": "view"}\n'
                "stop\n",
                encoding="utf-8",
            )
            t1 = time.monotonic()
            stock_issues = port_preflight.preflight_stock_scenario(bad_stock, root=root, packages={"demo.mmc": "a" * 64})
            dt2 = time.monotonic() - t1
            self.assertLess(dt2, 2.0)
            self.assertGreaterEqual(len(stock_issues), 2)
            self.assertTrue(any("cmd tp centers bare" in i["error"] for i in stock_issues))
            self.assertTrue(any("duplicate screenshot" in i["error"] for i in stock_issues))

            # Valid native & stock fixtures pass fast preflight cleanly.
            good_native = root / "tests" / "scenarios" / "good-native.txt"
            good_native.write_text("mods target/mods/demo.mmc\nstart\ncmd list\nawait 5 players\nstop\n", encoding="utf-8")
            self.assertEqual(
                port_preflight.preflight_native_scenario(good_native, root=root, packages={"demo.mmc": "a" * 64}),
                [],
            )

            good_stock = root / "tests" / "client" / "good-stock.txt"
            good_stock.write_text(
                "# packages: demo.mmc\nstart\nclient join\ncmd tp TestClient 10.0 64 20.0\n"
                'client wait_position {"pos": [10.0, 64, 20.0], "tolerance": 0.1}\nstop\n',
                encoding="utf-8",
            )
            self.assertEqual(
                port_preflight.preflight_stock_scenario(good_stock, root=root, packages={"demo.mmc": "a" * 64}),
                [],
            )

    def test_cohort_submission_rejects_bad_fixture_and_records_preflight_telemetry(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            qdir = root / "q"
            (root / "tests" / "client").mkdir(parents=True)
            (root / "tests" / "client" / "broken.txt").write_text(
                "# packages: demo.mmc\nstart\nclient join\ncmd tp TestClient 5 64 5\n"
                'client wait_position {"pos": [5, 64, 5], "tolerance": 0.1}\nstop\n',
                encoding="utf-8",
            )
            plan = {
                "version": 1,
                "revision": "1" * 40,
                "tasks": [{
                    "id": "stock-broken", "kind": "stock", "after": [],
                    "scenario": "broken", "port": 31000,
                    "kit": {"packages": {"demo.mmc": "a" * 64}},
                    "harness": {}, "rigs": False, "rig": {},
                }],
            }
            plan_path = root / "cohort.json"
            plan_path.write_text(json.dumps(plan), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "fast preflight rejected cohort"):
                port_queue.cohort_submission(root, plan_path, qdir=qdir)
            status = port_queue.queue_status(qdir)
            self.assertEqual(status["utilization"]["preflight_rejections"], 1)

    def test_pack_mod_unproved_cache_never_skips_unchanged_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "Cargo.toml").write_text('[workspace]\n[workspace.package]\nversion = "0.1.0"\n', encoding="utf-8")
            (root / "Cargo.lock").write_text("version = 3\n", encoding="utf-8")
            (root / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.85.0"\n', encoding="utf-8")
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "Cargo.toml").write_text('[package]\nname = "moddedmc-api"\n', encoding="utf-8")
            (root / "api" / "src" / "abi.rs").write_text("pub const ABI_VERSION: u32 = 7;\n", encoding="utf-8")
            (root / "mods" / "demo" / "src").mkdir(parents=True)
            (root / "mods" / "demo" / "Cargo.toml").write_text(
                '[package]\nname = "demo"\nversion.workspace = true\n', encoding="utf-8",
            )
            (root / "mods" / "demo" / "src" / "lib.rs").write_text("pub fn v1() {}\n", encoding="utf-8")

            cache_dir = root / "mod-cache"
            out1 = root / "out1"
            out2 = root / "out2"
            _, entry_lib, file_pattern = pack_mod.host_lib_spec()
            built_lib = root / "target" / "pack" / file_pattern.format(stem="demo")
            built_lib.parent.mkdir(parents=True, exist_ok=True)
            built_lib.write_bytes(b"fake-compiled-shared-lib-v1")

            with (mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": str(root / "target")}, clear=True),
                  mock.patch.object(pack_mod.subprocess, "run") as cargo_run,
                  mock.patch.object(pack_mod, "guard_shared_sdk_cache", return_value=None) as guard):
                p1 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out1, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 1)
                self.assertTrue(p1.is_file())

                # Even unchanged source must pass the normal Cargo/SDK gate.
                p2 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out2, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 2)
                with zipfile.ZipFile(p1) as first, zipfile.ZipFile(p2) as second:
                    self.assertEqual(first.read(entry_lib), b"fake-compiled-shared-lib-v1")
                    self.assertEqual(second.read(entry_lib), first.read(entry_lib))
                    self.assertEqual(second.read("mod.json"), first.read("mod.json"))

                # Changed source also takes the normal path and packs the new output.
                (root / "mods" / "demo" / "src" / "lib.rs").write_text("pub fn v2() {}\n", encoding="utf-8")
                built_lib.write_bytes(b"fake-compiled-shared-lib-v2")
                p2 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out2, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 3)
                self.assertEqual(guard.call_count, 3)
                with zipfile.ZipFile(p2) as changed:
                    self.assertEqual(changed.read(entry_lib), b"fake-compiled-shared-lib-v2")
                self.assertFalse(cache_dir.exists())

    def test_async_pipeline_status_and_queue_utilization_metrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            qdir = root / "q"
            s1 = port_queue.submit_job([sys.executable, "-c", "print('m1')"], root=root, qdir=qdir, lane="create", autostart=False)
            s2 = port_queue.submit_job([sys.executable, "-c", "print('m2')"], root=root, qdir=qdir, lane="create", autostart=False)
            pipe = port_queue.pipeline_status(qdir=qdir, lane="create", target_depth=3)
            self.assertEqual(pipe["in_flight_count"], 2)
            self.assertEqual(pipe["slots_to_fill"], 1)
            self.assertEqual(pipe["next_action"], "submit_next_mechanic")

            port_queue.run_worker(qdir, idle_exit=0, max_cycles=50, poll_interval=0.02)
            pipe_done = port_queue.pipeline_status(qdir=qdir, lane="create", target_depth=3, ack=True)
            self.assertEqual(pipe_done["in_flight_count"], 0)
            self.assertEqual(pipe_done["completed_unacked_count"], 2)
            self.assertEqual(pipe_done["next_action"], "drain_and_submit")

            st = port_queue.queue_status(qdir)
            util = st["utilization"]
            self.assertIn("active_pct", util)
            self.assertIn("empty_pct", util)
            self.assertIn("failure_burn_pct", util)
            self.assertIn("warm_pool", util)
            self.assertEqual(util["passed_count"], 2)
            self.assertEqual(util["failed_count"], 0)
            self.assertEqual(util["failure_rate_pct"], 0.0)

    def test_lane_policy_enforces_single_importer_lane_cap(self):
        ok_policy = port_lanes.evaluate_lane_policy(
            {"importer": {"total": 2}, "create": {"total": 3}, "pack": {"total": 2}},
            {"importer": 2, "create": 5, "pack": 5, "host": 4, "stateful": 4, "encounters": 4},
        )
        self.assertTrue(ok_policy["compliant"])
        self.assertEqual(ok_policy["active_importer_lanes"], ["importer"])

        bad_policy = port_lanes.evaluate_lane_policy(
            {"importer": {"total": 1}, "importer-extra": {"total": 1}, "create": {"total": 1}},
            {"importer": 6, "importer-extra": 4, "create": 2},
        )
        self.assertFalse(bad_policy["compliant"])
        self.assertGreaterEqual(len(bad_policy["violations"]), 2)

    def test_sweep_open_pr_audit_classifies_drafts_and_ready_prs(self):
        now = 1_800_000_000.0
        sample_prs = [
            {
                "number": 100, "title": "fix(create): handle belt edge", "isDraft": False,
                "headRefName": "fix/belt", "author": {"login": "alice"},
                "updatedAt": "2027-01-14T00:00:00Z", "mergeable": "MERGEABLE",
                "reviewDecision": "", "statusCheckRollup": [{"conclusion": "SUCCESS"}],
            },
            {
                "number": 101, "title": "feat(alexscaves): draft ready", "isDraft": True,
                "headRefName": "feat/caves", "author": {"login": "bob"},
                "updatedAt": "2027-01-14T00:00:00Z", "mergeable": "MERGEABLE",
                "reviewDecision": "", "statusCheckRollup": [{"conclusion": "SUCCESS"}],
            },
            {
                "number": 102, "title": "fix(importer): broken draft", "isDraft": True,
                "headRefName": "fix/imp", "author": {"login": "bob"},
                "updatedAt": "2027-01-14T00:00:00Z", "mergeable": "CONFLICTING",
                "reviewDecision": "", "statusCheckRollup": [{"conclusion": "FAILURE"}],
            },
        ]
        with mock.patch.object(port_lanes, "audit_git_importer_share", return_value={"importer_share_pct": 12.0}):
            report = port_sweep.audit_open_prs(Path("."), pr_data=sample_prs, stale_days=7, now_ts=now)
        self.assertEqual(report["counts"]["ready_to_merge"], 1)
        self.assertEqual(report["counts"]["draft_ci_passing"], 1)
        self.assertEqual(report["counts"]["draft_ci_failing_or_conflict"], 1)
        self.assertEqual(report["importer_pr_count"], 1)

    def test_run_port_tests_shards_single_class_and_binpacks_multi_class_modules(self):
        with tempfile.TemporaryDirectory() as tmp:
            scripts_dir = Path(tmp).resolve()
            # Huge single-class module (>= 100 KB, >= 24 test methods) -> method-sharded batches.
            methods = "\n".join(f"    def test_case_{i:02d}(self): pass" for i in range(36))
            padding = "# " + ("x" * 105_000) + "\n"
            (scripts_dir / "test_port_big_single.py").write_text(
                f"import unittest\n{padding}class BigSingle(unittest.TestCase):\n{methods}\n",
                encoding="utf-8",
            )
            # Huge multi-class module (>= 100 KB, 24 classes) -> LPT bin-packed into 8 batches.
            classes = "\n".join(
                f"class Multi{i:02d}(unittest.TestCase):\n    def test_a(self): pass\n" + ("    # pad\n" * (i + 1))
                for i in range(24)
            )
            (scripts_dir / "test_port_big_multi.py").write_text(
                f"import unittest\n{padding}{classes}\n",
                encoding="utf-8",
            )
            # Small module -> single unsharded batch.
            (scripts_dir / "test_port_small.py").write_text(
                "import unittest\nclass Small(unittest.TestCase):\n    def test_ok(self): pass\n",
                encoding="utf-8",
            )

            batches = run_port_tests.discover_batches(scripts_dir, "test_port_*.py", shard_large=True)
            by_prefix = {}
            for label, targets in batches:
                by_prefix.setdefault(label.split(".")[0].split("#")[0], []).append((label, targets))

            # Single-class module sharded into 3 method batches covering all 36 methods with no duplicates.
            single_batches = by_prefix["test_port_big_single"]
            self.assertEqual(len(single_batches), 3)
            single_targets = [t for _, ts in single_batches for t in ts]
            self.assertEqual(len(single_targets), 36)
            self.assertEqual(len(set(single_targets)), 36)

            # Multi-class module LPT-packed into 8 batches covering all 24 classes.
            multi_batches = by_prefix["test_port_big_multi"]
            self.assertEqual(len(multi_batches), 8)
            multi_targets = [t for _, ts in multi_batches for t in ts]
            self.assertEqual(len(multi_targets), 24)
            self.assertEqual(len(set(multi_targets)), 24)

            # Small module remains a single target.
            self.assertEqual(by_prefix["test_port_small"], [("test_port_small", ["test_port_small"])])

            # --no-shard disables both method and class sharding.
            unsharded = run_port_tests.discover_modules(scripts_dir, "test_port_*.py")
            self.assertEqual(unsharded, ["test_port_big_multi", "test_port_big_single", "test_port_small"])

    def test_java_fixture_reuses_warm_reader_scope_by_default_and_honors_opt_out(self):
        import port_classfile
        from port_test_fixture import JavaFixture

        class DefaultFixture(JavaFixture):
            pass

        class ColdFixture(JavaFixture):
            REUSE_READER_PROCESS = False

        self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
        DefaultFixture.setUpClass()
        try:
            self.assertIsNotNone(port_classfile._REGISTRATION_PROCESS.get())
        finally:
            DefaultFixture.tearDownClass()
        self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())

        ColdFixture.setUpClass()
        try:
            self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
        finally:
            ColdFixture.tearDownClass()

        with mock.patch.dict(os.environ, {"MMC_TEST_COLD_READER": "1"}):
            DefaultFixture.setUpClass()
            try:
                self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
            finally:
                DefaultFixture.tearDownClass()

    def test_warm_compare_methods_matches_cold_and_recovers_after_bad_frame(self):
        import struct
        import port_classfile
        from port_test_fixture import JavaFixture

        class _Build(JavaFixture):
            def runTest(self):
                pass

        b1, b2 = _Build(), _Build()
        b1.setUp()
        b2.setUp()
        try:
            b1.compile_fixture({"demo/Sample": "public class Sample { public int a() { return 1; } }"})
            b2.compile_fixture({"demo/Sample": "public class Sample { public int a() { return 2; } public int b() { return 3; } }"})
            raw1 = (b1.root / "demo/Sample.class").read_bytes()
            raw2 = (b2.root / "demo/Sample.class").read_bytes()
            pair_same = bytearray(struct.pack(">I", len(raw1)) + raw1 + struct.pack(">I", len(raw1)) + raw1)
            pair_diff = bytearray(struct.pack(">I", len(raw1)) + raw1 + struct.pack(">I", len(raw2)) + raw2)

            cold_same = port_classfile.read_classes("CompareMethods", pair_same)
            cold_diff = port_classfile.read_classes("CompareMethods", pair_diff)
            with mock.patch.object(port_classfile.subprocess, "Popen", wraps=port_classfile.subprocess.Popen) as launches:
                with port_classfile.reuse_registration_process():
                    warm_same = port_classfile.read_classes("CompareMethods", pair_same)
                    warm_diff = port_classfile.read_classes("CompareMethods", pair_diff)
                    self.assertEqual(warm_same, cold_same)
                    self.assertEqual(warm_diff, cold_diff)
                    self.assertEqual(launches.call_count, 1)
                    oversized = bytearray(struct.pack(">I", (33 << 20)))
                    with self.assertRaisesRegex(ValueError, "CompareMethods failed"):
                        port_classfile.read_classes("CompareMethods", oversized)
                    recovered = port_classfile.read_classes("CompareMethods", pair_diff)
                    self.assertEqual(recovered, cold_diff)
                    self.assertEqual(launches.call_count, 2)
        finally:
            b1.tearDown()
            b2.tearDown()


if __name__ == "__main__":
    unittest.main()
