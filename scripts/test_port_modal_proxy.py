"""Tests for multi-account Modal proxy, failover, delta sync, timeout kill, receipt writeback, and BackendRouter."""

import base64
from contextlib import closing
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from unittest import mock

import modal_proxy
import modal_worker
import port_backends
import port_delta
import port_queue


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(
        ["git", *args], cwd=str(cwd), check=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )


def _make_git_repo(root: Path) -> Path:
    repo = root / "repo"
    repo.mkdir()
    _git(repo, "init", "-b", "main")
    _git(repo, "config", "user.email", "test@example.invalid")
    _git(repo, "config", "user.name", "Test")
    (repo / ".gitignore").write_text("/target/\n/cache/\n/run/\n", encoding="utf-8")
    (repo / "src").mkdir()
    (repo / "src" / "lib.rs").write_text("pub fn answer() -> i32 { 1 }\n", encoding="utf-8")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "init")
    return repo


def _public_check_plan(root: Path, *, bad_registry: bool = False) -> tuple[Path, dict]:
    repo = _make_git_repo(root)
    (repo / ".cargo").mkdir()
    (repo / "mods/demo/src").mkdir(parents=True)
    files = {
        "Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["mods/demo"]\n',
        "Cargo.lock": ('version = 4\n[[package]]\nname = "demo"\nversion = "0.1.0"\n'
                       + ('source = "registry+https://example.invalid/index"\n' if bad_registry else "")),
        "rust-toolchain.toml": '[toolchain]\nchannel = "1.100.0"\n',
        ".cargo/config.toml": '[build]\ntarget-dir = "target"\n',
        "LICENSE": "Test public source license\n",
        "mods/demo/Cargo.toml": '[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2024"\n',
        "mods/demo/src/lib.rs": 'pub const TEST_DATA: &str = include_str!("data.json");\n',
        "mods/demo/src/data.json": '{"proof":true}\n',
    }
    for name, body in files.items():
        (repo / name).write_text(body, encoding="utf-8")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "public check source fixture")
    def read(*args):
        return subprocess.check_output(["git", *args], cwd=repo).decode("ascii").strip()

    head, tree = read("rev-parse", "HEAD"), read("rev-parse", "HEAD^{tree}")
    rows = []
    for name in sorted(files):
        meta, path = read("ls-tree", "-l", head, "--", name).split("\t")
        mode, kind, blob, size = meta.split()
        assert kind == "blob"
        rows.append({"path": path, "mode": mode, "git_blob": blob, "bytes": int(size)})
    plan = {"repo": "devmogged/moddedMC-rust", "public": True, "toolchain": "1.100.0",
            "head": head, "rootTree": tree, "rows": rows,
            "rowsSHA": hashlib.sha256(json.dumps(rows, separators=(",", ":")).encode()).hexdigest(),
            "command": "cargo check --locked --tests -p demo --message-format=json"}
    return repo, plan


class ModalProxyAndRouterTests(unittest.TestCase):
    def test_public_check_packs_exact_git_objects_not_dirty_worktree(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, plan = _public_check_plan(Path(tmp))
            source = repo / "mods/demo/src/lib.rs"
            original = subprocess.check_output(["git", "show", "HEAD:mods/demo/src/lib.rs"], cwd=repo)
            source.write_text("dirty private working bytes\n", encoding="utf-8")
            (repo / "mods/demo/src/untracked.rs").write_text("untracked private data\n", encoding="utf-8")
            data_rows = [r for r in plan["rows"] if r["path"].endswith(".json")]
            data_sha = hashlib.sha256(json.dumps(data_rows, separators=(",", ":")).encode()).hexdigest()
            packed = port_delta.pack_public_check(repo, plan, compile_data_sha=data_sha)
            self.assertEqual(packed["file_count"], len(plan["rows"]))
            self.assertEqual(packed["blob_bytes"], sum(r["bytes"] for r in plan["rows"]))
            self.assertEqual(packed["archive_sha256"], hashlib.sha256(packed["archive"]).hexdigest())
            with tarfile.open(fileobj=io.BytesIO(packed["archive"])) as tar:
                self.assertEqual(tar.getnames(), [r["path"] for r in plan["rows"]])
                self.assertIn("LICENSE", tar.getnames())
                self.assertEqual(tar.extractfile("mods/demo/src/lib.rs").read(), original)
                self.assertNotIn("mods/demo/src/untracked.rs", tar.getnames())
                for row in plan["rows"]:
                    member = tar.getmember(row["path"])
                    self.assertTrue(member.isfile())
                    body = tar.extractfile(member).read()
                    self.assertIn(f'{hashlib.sha256(body).hexdigest()}  {row["path"]}\n'.encode(),
                                  packed["checksums"])


    def test_public_manifest_draft_is_exact_immutable_and_no_provider(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, original = _public_check_plan(Path(tmp))
            source = repo / "mods/demo/src/lib.rs"
            source.write_text("dirty private bytes\n", encoding="utf-8")
            (source.parent / "untracked.rs").write_text("untracked private bytes\n", encoding="utf-8")
            def getter(url):
                if url.endswith(original["head"]):
                    return {"sha": original["head"], "tree": {"sha": original["rootTree"]}}
                return {"private": False, "visibility": "public", "full_name": "devmogged/moddedMC-rust"}

            with (mock.patch.object(modal_proxy, "_run_public_sdk", side_effect=AssertionError("provider")),
                  mock.patch.object(modal_proxy, "ModalAccountPool", side_effect=AssertionError("pool"))):
                draft = modal_proxy.public_check_manifest(
                    repo, original["head"], "demo", ["mods/demo/src/data.json"], getter=getter)
                with self.assertRaisesRegex(ValueError, "not independently public"):
                    modal_proxy.public_check_manifest(repo, original["head"], "demo", [],
                                                     getter=lambda _: {"private": True})
            self.assertEqual(draft["rows"], original["rows"])
            self.assertEqual(draft["rowsSHA"], original["rowsSHA"])
            self.assertEqual(draft["selected"], ["mods/demo"])
            data = [row for row in original["rows"] if row["path"].endswith(".json")]
            self.assertEqual(draft["compileDataSHA"], port_delta._public_rows_sha(data))

    def test_public_manifest_real_workspace_targets_local_roots_and_exact_includes(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, _ = _public_check_plan(Path(tmp))
            files = {
                "Cargo.toml": '[workspace]\nresolver="3"\nmembers=["mods/*","shared/helper"]\n'
                              '[workspace.package]\nlicense-file="LICENSE"\n'
                              '[workspace.dependencies]\nhelper={path="shared/helper"}\n',
                "Cargo.lock": ('version = 4\n[[package]]\nname="demo"\nversion="0.1.0"\n'
                               'dependencies=["helper"]\n[[package]]\nname="helper"\nversion="0.1.0"\n'
                               '[[package]]\nname="other"\nversion="0.1.0"\n'),
                "mods/demo/Cargo.toml": '[package]\nname="demo"\nversion="0.1.0"\nedition="2024"\n'
                                       'license-file.workspace=true\n'
                                       '[dependencies]\nhelper.workspace=true\n',
                "mods/demo/src/lib.rs": ('#[path = "local.rs"]\nmod local;\n'
                                         '#[path = "../../../shared/direct.rs"]\nmod direct;\n'
                                         'include!("more.rs");\n'
                                         'const A:&str=include_str!(concat!("data", ".json",));\n'
                                         'const B:&str=include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/data.json"));\n'),
                "mods/demo/src/local.rs": "pub fn local() {}\n",
                "mods/demo/src/more.rs": "const EXTRA: u8 = 1;\n",
                "shared/direct.rs": '#[path = "second.rs"]\nmod second;\npub fn direct() {}\n',
                "shared/second.rs": "pub fn second() {}\n",
                "shared/helper/Cargo.toml": '[package]\nname="helper"\nversion="0.1.0"\nedition="2024"\n'
                                          'license-file="LICENSE.md"\n',
                "shared/helper/src/lib.rs": "pub fn helper() {}\n",
                "shared/helper/src/more.rs": "fn helper2() {}\n",
                "shared/helper/LICENSE.md": "Public helper license\n",
                "mods/other/Cargo.toml": '[package]\nname="other"\nversion="0.1.0"\nedition="2024"\n'
                                        '[[bin]]\nname="extra"\npath="src/extra.rs"\n',
                "mods/other/src/lib.rs": "pub fn other() {}\n",
                "mods/other/src/extra.rs": "fn main() {}\n",
                "mods/other/src/bin/cli/main.rs": "fn main() {}\n",
                "mods/other/tests/recipe.rs": "#[test] fn marker() {}\n",
                "mods/other/examples/tool/main.rs": "fn main() {}\n",
                "mods/other/build.rs": "fn main() {}\n",
                "mods/other/src/unselected.rs": "fn unselected() {}\n",
                "mods/other/tests/data/private.json": "{}\n",
                "mods/other/LICENSE.md": "Not part of selected public check\n",
            }
            for name, body in files.items():
                path = repo / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(body, encoding="utf-8")
            _git(repo, "add", ".")
            _git(repo, "commit", "-m", "public workspace closure fixture")
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo).decode().strip()
            plan = port_delta.prepare_public_check_manifest(repo, head, "demo",
                                                            compile_data=["mods/demo/src/data.json"])
            self.assertEqual(plan["selected"], ["mods/demo", "shared/helper"])
            actual = {row["path"] for row in plan["rows"]}
            self.assertEqual(actual, set(files) - {"mods/other/src/unselected.rs",
                                                  "mods/other/tests/data/private.json",
                                                  "mods/other/LICENSE.md"}
                             | {".cargo/config.toml", "LICENSE", "rust-toolchain.toml",
                                "mods/demo/src/data.json"})
            self.assertEqual(plan["rowsSHA"], port_delta._public_rows_sha(plan["rows"]))
            (repo / "shared/direct.rs").write_text("pub fn direct() {} mod /* comment */ hidden;\n", encoding="utf-8")
            _git(repo, "add", ".")
            _git(repo, "commit", "-m", "unsupported implicit shared module")
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo).decode().strip()
            with self.assertRaisesRegex(ValueError, "implicit or ambiguous shared public module"):
                port_delta.prepare_public_check_manifest(repo, head, "demo",
                                                          compile_data=["mods/demo/src/data.json"])

    def test_public_manifest_refuses_uncertain_or_unapproved_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, plan = _public_check_plan(Path(tmp))
            for inputs in ([], ["mods/demo/src/data.json", "mods/demo/src/extra.json"],
                           ["mods/demo/src/data.json", "mods/demo/src/data.json"],
                           ["mods/demo/src/music.ogg"]):
                with self.subTest(inputs=inputs), self.assertRaises(ValueError):
                    port_delta.prepare_public_check_manifest(repo, plan["head"], "demo", compile_data=inputs)

            before = {
                "mods/demo/src/lib.rs": (repo / "mods/demo/src/lib.rs").read_text(),
                "mods/demo/Cargo.toml": (repo / "mods/demo/Cargo.toml").read_text(),
            }
            approved = ["mods/demo/src/data.json"]
            for path, body, message, inputs in (
                ("mods/demo/src/lib.rs", 'const X:&str=include_str!(concat!(env!("OUT_DIR"),"/data.json"));\n',
                 "unsupported public compile include", approved),
                ("mods/demo/src/lib.rs", 'const X:&str=include_str /* outer /* nested */ */ !("data.json");\n',
                 "unsupported public compile include trivia", []),
                ("mods/demo/src/lib.rs", 'use std::include_str as read; const X:&str=read!("data.json");\n',
                 "unsupported public compile include alias", []),
                ("mods/demo/src/lib.rs", '#[path = "../outside.rs"]\nmod outside;\n',
                 "public module path outside selected Rust closure", []),
                ("mods/demo/src/lib.rs", '#[cfg_attr(test, path = "../outside.rs")]\nmod outside;\n',
                 "unsupported conditional public module path", []),
                ("mods/demo/src/lib.rs", '#[path /* comment */ = "outside.rs"]\nmod outside;\n',
                 "unsupported public module path", []),
                ("mods/demo/src/lib.rs", 'mod inside {\n#[path = "outside.rs"]\nmod outside;\n}\n',
                 "unsupported public module path", []),
                ("mods/demo/src/lib.rs", '#[path = "../../../shared/missing.rs"]\nmod missing;\n',
                 "missing public manifest input", []),
                ("mods/demo/Cargo.toml", before["mods/demo/Cargo.toml"] +
                 '\n[dependencies]\nunknown={path="../../missing"}\n', "unresolved local public Cargo dependency", approved),
                ("mods/demo/Cargo.toml", before["mods/demo/Cargo.toml"] +
                 '\n[dev_dependencies]\nunknown={path="../../missing"}\n', "deprecated public Cargo dependency table", approved),
                ("mods/demo/Cargo.toml", before["mods/demo/Cargo.toml"] +
                 '\n[build_dependencies]\nunknown={path="../../missing"}\n', "deprecated public Cargo dependency table", approved),
                ("mods/demo/Cargo.toml", before["mods/demo/Cargo.toml"] +
                 '\nlicense-file="LICENSE.txt"\n', "unsupported public Cargo license-file", approved),
                ("mods/demo/Cargo.toml", before["mods/demo/Cargo.toml"] +
                 '\nlicense-file="LICENSE.md"\n', "missing exact declared public Cargo license-file", approved),
                ("mods/demo/Cargo.toml", before["mods/demo/Cargo.toml"] +
                 '\nlicense-file.workspace=true\n', "unresolved public Cargo license-file", approved),
                ("mods/demo/build.rs", "fn main() {}\n", "review selected public Cargo build script", approved),
            ):
                file = repo / path
                file.write_text(body, encoding="utf-8")
                _git(repo, "add", ".")
                _git(repo, "commit", "-m", "unsupported public manifest fixture")
                head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo).decode().strip()
                with self.subTest(path=path, message=message), self.assertRaisesRegex(ValueError, message):
                    port_delta.prepare_public_check_manifest(repo, head, "demo", compile_data=inputs)
                if path in before:
                    file.write_text(before[path], encoding="utf-8")
                else:
                    file.unlink()
                _git(repo, "add", ".")
                _git(repo, "commit", "-m", "restore reviewed public manifest fixture")


    def test_public_check_uses_original_tree_membership_and_checkout_context(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_public_tree_context)

    def _exercise_public_tree_context(self, root):
        repo, plan = _public_check_plan(root)
        data_sha = port_delta._public_rows_sha([r for r in plan["rows"] if r["path"].endswith(".json")])
        path = "mods/demo/src/lib.rs"

        def raw(*args):
            return subprocess.check_output(["git", *args], cwd=repo).decode("ascii").strip()

        public_tree = plan["rootTree"]
        original = port_delta.pack_public_check(repo, plan, compile_data_sha=data_sha)
        self.assertEqual(original["tree"], public_tree)

        def draft(checkout=repo):
            return port_delta.prepare_public_check_manifest(
                checkout, plan["head"], "demo", compile_data=["mods/demo/src/data.json"])

        prepared = draft()
        self.assertEqual(prepared["rootTree"], public_tree)
        self.assertEqual(prepared["rows"], plan["rows"])
        self.assertEqual(prepared["rowsSHA"], plan["rowsSHA"])
        self.assertEqual(prepared["compileDataSHA"], data_sha)
        # These are invented bytes in an owned fixture, not other repository
        # content. The shadow tree is not the selected public commit's tree.
        (repo / path).write_bytes(b"// inert shadow fixture source\n")
        _git(repo, "add", path)
        _git(repo, "commit", "-m", "owned shadow tree")
        shadow_tree = raw("rev-parse", "HEAD^{tree}")
        self.assertNotEqual(shadow_tree, public_tree)
        _git(repo, "replace", public_tree, shadow_tree)
        # Raw Git still reports the original root tree identity, but its
        # membership lookup traverses the local replacement.
        self.assertEqual(raw("rev-parse", f'{plan["head"]}^{{tree}}'), public_tree)
        reported, found = raw("ls-tree", "-l", plan["head"], "--", path).split("\t")
        mode, kind, blob, size = reported.split()
        self.assertEqual((found, mode, kind), (path, "100644", "blob"))
        row = next(r for r in plan["rows"] if r["path"] == path)
        self.assertNotEqual(blob, row["git_blob"])
        wrong_rows = [dict(r, git_blob=blob, bytes=int(size)) if r["path"] == path else dict(r)
                      for r in plan["rows"]]
        wrong = dict(plan, rows=wrong_rows, rowsSHA=port_delta._public_rows_sha(wrong_rows))
        with self.assertRaisesRegex(ValueError, "disagree with the pinned Git tree"):
            port_delta.pack_public_check(repo, wrong, compile_data_sha=data_sha)

        # The checked reader still packages the original authorized fixture,
        # never the shadow tree even before the local replacement is removed.
        self.assertEqual(port_delta.pack_public_check(repo, plan, compile_data_sha=data_sha), original)
        self.assertEqual(draft(), prepared)
        _git(repo, "replace", "-d", public_tree)
        with self.assertRaisesRegex(ValueError, "selected root"):
            port_delta.pack_public_check(repo / "mods/demo", plan, compile_data_sha=data_sha)
        with self.assertRaisesRegex(ValueError, "selected root"):
            draft(repo / "mods/demo")

        # A separate owned caller repository is provided by the sentinel
        # helper. All mutating commands above ran outside the hostile context.
        caller = root.parent / "caller"
        hostile = {
            "GIT_DIR": str(caller / ".git"),
            "GIT_WORK_TREE": str(repo),
            "GIT_INDEX_FILE": str(caller / ".git/index"),
            "GIT_CONFIG_COUNT": "1",
            "GIT_CONFIG_KEY_0": "core.worktree",
            "GIT_CONFIG_VALUE_0": str(repo),
            "GIT_CONFIG_NOSYSTEM": "0",
            "GIT_CONFIG_GLOBAL": str(caller / ".git/config"),
            "GIT_NO_REPLACE_OBJECTS": "0",
            "git_no_lazy_fetch": "0",
            "GIT_ALLOW_PROTOCOL": "file",
        }
        with (mock.patch.dict(os.environ, hostile),
              mock.patch.object(port_delta.subprocess, "run", wraps=port_delta.subprocess.run) as calls):
            self.assertEqual(port_delta.pack_public_check(repo, plan, compile_data_sha=data_sha), original)
            self.assertEqual(draft(), prepared)
        self.assertTrue(calls.call_args_list)
        overrides = {
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_NO_REPLACE_OBJECTS": "1",
            "GIT_NO_LAZY_FETCH": "1",
            "GIT_ALLOW_PROTOCOL": "",
            "GIT_OPTIONAL_LOCKS": "0",
            "GIT_TERMINAL_PROMPT": "0",
        }
        redirected = {key.upper() for key in hostile} - set(overrides)
        for call in calls.call_args_list:
            self.assertIn("--no-replace-objects", call.args[0])
            env = call.kwargs["env"]
            self.assertFalse(redirected & {key.upper() for key in env})
            self.assertEqual({key: env[key] for key in overrides}, overrides)

    def test_public_check_refuses_unreviewed_data_and_non_public_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, plan = _public_check_plan(Path(tmp))
            sha = port_delta._public_rows_sha([r for r in plan["rows"] if r["path"].endswith(".json")])
            for bad_data in (None, "0" * 64):
                with self.assertRaisesRegex(ValueError, "compile data"):
                    port_delta.pack_public_check(repo, plan, compile_data_sha=bad_data)
            for bad in (dict(plan, public=False), dict(plan, toolchain="stable"),
                        dict(plan, command="cargo build -p demo"), dict(plan, rowsSHA="1" * 64),
                        dict(plan, rootTree="2" * 40)):
                with self.subTest(bad=bad.keys()), self.assertRaises(ValueError):
                    port_delta.pack_public_check(repo, bad, compile_data_sha=sha)
            rows = [r for r in plan["rows"] if r["path"] != "LICENSE"]
            with self.assertRaisesRegex(ValueError, "workspace root inputs"):
                port_delta.pack_public_check(repo, dict(plan, rows=rows, rowsSHA=port_delta._public_rows_sha(rows)),
                                             compile_data_sha=sha)
            for path, mode in (("mods/demo/src/music.ogg", "100644"), ("mods/demo/src/../x.rs", "100644"),
                               ("mods/demo/src/link.rs", "120000"), ("mods/demo/.env", "100644")):
                extra = {"path": path, "mode": mode, "git_blob": "0" * 40, "bytes": 1}
                rows = sorted([*plan["rows"], extra], key=lambda r: r["path"])
                bad = dict(plan, rows=rows, rowsSHA=port_delta._public_rows_sha(rows))
                with self.subTest(path=path), self.assertRaises(ValueError):
                    port_delta.pack_public_check(repo, bad, compile_data_sha=sha)
        with tempfile.TemporaryDirectory() as tmp:
            repo, plan = _public_check_plan(Path(tmp), bad_registry=True)
            sha = port_delta._public_rows_sha([r for r in plan["rows"] if r["path"].endswith(".json")])
            with self.assertRaisesRegex(ValueError, "checksum-locked crates.io"):
                port_delta.pack_public_check(repo, plan, compile_data_sha=sha)

    def test_public_check_explicit_mode_requires_public_source_and_terminal_receipt(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, plan = _public_check_plan(Path(tmp))
            manifest = Path(tmp) / "manifest.json"
            raw = json.dumps(plan).encode()
            manifest.write_bytes(raw)
            sha = hashlib.sha256(raw).hexdigest()
            data_sha = port_delta._public_rows_sha([r for r in plan["rows"] if r["path"].endswith(".json")])
            getter = mock.Mock(side_effect=lambda url: (
                {"private": False, "visibility": "public", "full_name": "devmogged/moddedMC-rust"}
                if not url.endswith(plan["head"]) else {"sha": plan["head"], "tree": {"sha": plan["rootTree"]}}))

            def invoke(payload, profile, sdk_site):
                self.assertEqual(profile, "acct-test")
                self.assertEqual(payload["workspace"], "workspace-test")
                self.assertEqual(payload["package"], "demo")
                self.assertEqual(payload["package_manifest"], "mods/demo/Cargo.toml")
                directory = Path(payload["archive_path"]).parent
                self.assertEqual({p.name for p in directory.iterdir()},
                                 {"source.tar", "source.sha256", "files.sha256"})
                self.assertNotIn("env", payload)
                self.assertNotIn("delta", payload)
                artifact = "/tmp/mmc-public-target/debug/deps/libdemo.rmeta"
                events = [
                    {"reason": "compiler-artifact", "manifest_path": "/tmp/mmc-public-src/mods/demo/Cargo.toml",
                     "fresh": False, "profile": {"test": True}, "filenames": [artifact]},
                    {"reason": "build-finished", "success": True},
                    {"mmc_public_check": 1, "files": payload["file_count"],
                     "archive_sha256": payload["archive_sha256"], "lock_sha256": payload["lock_sha256"],
                     "checksums_sha256": payload["checksums_sha256"],
                     "source_verified_after": True, "metadata": [
                         {"path": artifact, "bytes": 0, "sha256": hashlib.sha256(b"").hexdigest()}]},
                ]
                cargo_raw = "".join(json.dumps(event) + "\n" for event in events[:-1]).encode()
                events[-1].update(cargo_elapsed_ns=1_000_000, cargo_json_bytes=len(cargo_raw),
                                  cargo_json_sha256=hashlib.sha256(cargo_raw).hexdigest())
                return {"exit_code": 0, "terminal_exit_code": 0, "workspace_verified": True,
                        "sandbox": "fake-only", "stdout": "release: 1.100.0\nhost: x86_64-unknown-linux-gnu\n"
                        "cargo 1.100.0 (fixture)\n" + "\n".join(json.dumps(event) for event in events) + "\n",
                        "stderr": ""}

            invoker = mock.Mock(side_effect=invoke)
            with (mock.patch.object(modal_proxy, "load_backends_config", side_effect=AssertionError("pool config")),
                  mock.patch.object(modal_proxy, "discover_modal_profiles", side_effect=AssertionError("discovery")),
                  mock.patch.object(modal_proxy, "ModalAccountPool", side_effect=AssertionError("account pool"))):
                common = dict(compile_data_sha=data_sha, getter=getter, invoker=invoker)
                review = modal_proxy.public_check(repo, manifest, sha, "acct-test", "workspace-test", **common)
                self.assertTrue(review["success"])
                self.assertFalse(review["executed"])
                invoker.assert_not_called()
                report = modal_proxy.public_check(repo, manifest, sha, "acct-test", "workspace-test",
                                                  execute=True, **common)
                self.assertTrue(report["success"])
                self.assertTrue(report["executed"])
                self.assertEqual(report["scope"], "check-only")
                invoker.assert_called_once()
                # The same explicit route never promotes a stale or unconfirmed result.
                payload = invoker.call_args.args[0]
                stale = dict(report["actual"], terminal_exit_code=None)
                self.assertFalse(modal_proxy._validate_public_check_result(stale, payload))
                def bind_raw_receipt(stdout):
                    lines = stdout.splitlines(keepends=True)
                    cargo = "".join(line for line in lines if line.startswith("{")
                                    and "reason" in json.loads(line)).encode()
                    for i, line in enumerate(lines):
                        if line.startswith("{") and json.loads(line).get("mmc_public_check") == 1:
                            receipt = json.loads(line)
                            receipt.update(cargo_json_bytes=len(cargo), cargo_json_sha256=hashlib.sha256(cargo).hexdigest())
                            lines[i] = json.dumps(receipt) + "\n"
                    return "".join(lines)

                changed = report["actual"]["stdout"].replace('"fresh": false', '"fresh": true')
                self.assertFalse(modal_proxy._validate_public_check_result(dict(report["actual"], stdout=changed),
                                                                         payload))
                stale = dict(report["actual"], stdout=bind_raw_receipt(changed))
                self.assertFalse(modal_proxy._validate_public_check_result(stale, payload))
                stale = dict(report["actual"], stdout=report["actual"]["stdout"].replace(
                    '"source_verified_after": true', '"source_verified_after": false'))
                self.assertFalse(modal_proxy._validate_public_check_result(stale, payload))
                traversal = report["actual"]["stdout"].replace(
                    "/tmp/mmc-public-target/debug/deps/libdemo.rmeta", "/tmp/mmc-public-target/../libdemo.rmeta")
                stale = dict(report["actual"], stdout=bind_raw_receipt(traversal))
                self.assertFalse(modal_proxy._validate_public_check_result(stale, payload))
                with self.assertRaisesRegex(ValueError, "not independently public"):
                    modal_proxy.public_check(repo, manifest, sha, "acct-test", "workspace-test",
                                             execute=True, compile_data_sha=data_sha,
                                             getter=lambda _: {"private": True}, invoker=invoker)
                invoker.assert_called_once()
                with self.assertRaisesRegex(ValueError, "manifest SHA"):
                    modal_proxy.public_check(repo, manifest, "0" * 64, "acct-test", "workspace-test",
                                             execute=True, **common)
                invoker.assert_called_once()

    def test_public_check_sdk_only_explicit_identity_no_mounts_no_secret_and_terminal_cleanup(self):
        modal = mock.Mock()
        workspace = modal.Workspace.from_context.return_value
        workspace.name = "different-workspace"
        payload = {"workspace": "workspace-test", "archive_path": "/public/source.tar",
                   "archive_manifest_path": "/public/source.sha256", "files_manifest_path": "/public/files.sha256",
                   "package": "demo", "package_manifest": "mods/demo/Cargo.toml",
                   "file_count": 8, "archive_sha256": "a" * 64, "lock_sha256": "b" * 64,
                   "checksums_sha256": "c" * 64}
        with self.assertRaisesRegex(ValueError, "identity did not match"):
            modal_proxy._run_public_sdk(modal, payload)
        modal.App.lookup.assert_not_called()
        modal.Sandbox.create.assert_not_called()
        workspace.name = "workspace-test"
        image = modal.Image.from_registry.return_value
        image.add_local_file.return_value = image
        sb = modal.Sandbox.create.return_value
        sb.object_id = "fake-sandbox"
        sb.poll.return_value = 0
        sb.stdout.read.return_value = ""
        sb.stderr.read.return_value = ""
        result = modal_proxy._run_public_sdk(modal, payload)
        self.assertEqual(result["terminal_exit_code"], 0)
        modal.Sandbox.create.assert_called_once()
        kwargs = modal.Sandbox.create.call_args.kwargs
        self.assertEqual(kwargs["volumes"], {})
        self.assertEqual(kwargs["secrets"], [])
        self.assertFalse(kwargs["include_oidc_identity_token"])
        self.assertNotIn("block_network", kwargs)
        self.assertNotIn("env", kwargs)
        self.assertEqual(kwargs["timeout"], modal_proxy.PUBLIC_CHECK_TIMEOUT)
        modal.OutboundRoute.tls.assert_called_once_with(domains=["index.crates.io", "static.crates.io"])
        modal.OutboundRoute.any.return_value.block.assert_called_once()
        modal.Image.from_registry.assert_called_once_with(modal_proxy.PUBLIC_CHECK_IMAGE,
                                                         platform="linux/amd64", add_python="3.12")
        self.assertEqual(image.add_local_file.call_count, 3)
        sb.terminate.assert_not_called()
        self.assertIn("check --locked --tests -p", modal_proxy._PUBLIC_CHECK_SCRIPT)
        self.assertIn("verify_source", modal_proxy._PUBLIC_CHECK_SCRIPT)

    def test_profile_discovery_reads_names_only_and_never_exposes_tokens(self):
        with tempfile.TemporaryDirectory() as tmp:
            toml_path = Path(tmp) / ".modal.toml"
            toml_path.write_text(
                '[acct-a]\ntoken_id = "ak-supersecret123456"\ntoken_secret = "as-topsecret987654"\nactive = true\n\n'
                '[acct-b]\ntoken_id = "ak-othersecret12345"\ntoken_secret = "as-othersecret98765"\n',
                encoding="utf-8",
            )
            profiles = modal_proxy.discover_modal_profiles(toml_path)
            self.assertEqual(profiles, ["acct-a", "acct-b"])

            cfg = modal_proxy.load_backends_config(Path(tmp) / "missing.json", toml_path=toml_path)
            serialized = json.dumps(cfg)
            self.assertNotIn("ak-supersecret", serialized)
            self.assertNotIn("as-topsecret", serialized)
            self.assertEqual(cfg["modal"]["profiles"], ["acct-a", "acct-b"])
            self.assertFalse(cfg["allow_local_laptop"])

            redacted = modal_proxy.redact_secrets("auth failed token_secret=as-topsecret987654 ak-supersecret123456")
            self.assertNotIn("as-topsecret", redacted)
            self.assertNotIn("ak-supersecret", redacted)

            # Explicit empty profiles list in backends.json disables Modal even when ~/.modal.toml has profiles.
            disabled_cfg = Path(tmp) / "disabled.json"
            disabled_cfg.write_text(json.dumps({"modal": {"profiles": []}}), encoding="utf-8")
            loaded_disabled = modal_proxy.load_backends_config(disabled_cfg, toml_path=toml_path)
            self.assertEqual(loaded_disabled["modal"]["profiles"], [])

    def test_multi_account_selection_affinity_and_quota_failover(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["modal"]["profiles"] = ["acct1", "acct2", "acct3"]
            cfg["modal"]["max_concurrency_per_account"] = 2
            cfg["modal"]["soft_spend_cap_usd_per_account"] = 25.0

            calls = []

            def fake_invoker(profile, payload, timeout_s):
                calls.append(profile)
                if profile == "acct1":
                    return {
                        "exit_code": 1,
                        "stderr_tail": "HTTP 402 Payment Required: monthly quota exhausted",
                        "infra_error": True,
                        "quota_error": True,
                    }
                return {
                    "exit_code": 0,
                    "stdout_tail": '{"ok": true}',
                    "stderr_tail": "",
                    "duration_s": 1.2,
                    "parsed_json": {"ok": True},
                    "receipts": [],
                }

            pool = modal_proxy.ModalAccountPool(config=cfg, state_dir=base / "state", invoker=fake_invoker)
            rc, res = pool.dispatch_job(
                cmd=[sys.executable, "-c", "print('hi')"],
                checkout_root=repo, kind="build", crates=["create"],
            )
            self.assertEqual(rc, 0)
            self.assertEqual(calls, ["acct1", "acct2"])
            self.assertEqual(res["modal_profile"], "acct2")
            self.assertEqual(len(res["attempts"]), 2)
            self.assertTrue(res["attempts"][0]["quota_failover"])

            # acct1 is now marked quota_exhausted; next build for `create` hits acct2 (warm crate affinity).
            st = pool.status()
            by_prof = {a["profile"]: a for a in st["accounts"]}
            self.assertEqual(by_prof["acct1"]["health"], "quota_exhausted")
            self.assertEqual(by_prof["acct2"]["health"], "healthy")
            self.assertIn("create", by_prof["acct2"]["warm_crates"])

            chosen = pool.acquire_account(crates=["create"])
            self.assertEqual(chosen, "acct2")
            # While acct2 has in_flight=1, another concurrent job spills to acct3 (least in-flight).
            chosen2 = pool.acquire_account(crates=["create"])
            self.assertEqual(chosen2, "acct3")
            pool.release_account("acct2", kind="build", ok=True, elapsed_s=0.5)
            pool.release_account("acct3", kind="build", ok=True, elapsed_s=0.5)

            # Trip remaining accounts -> ModalPoolExhaustedError.
            pool.release_account("acct2", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
            pool.release_account("acct3", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
            with self.assertRaises(modal_proxy.ModalPoolExhaustedError):
                pool.acquire_account()

            # Resetting an account restores healthy dispatch.
            pool.reset_account("acct1", clear_spend=True)
            self.assertEqual(pool.acquire_account(), "acct1")

    def test_dirty_worktree_delta_roundtrip_receipt_writeback_and_secret_exclusion(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)

            # Create dirty tracked edit, valid untracked fixture, and excluded secret/build files.
            (repo / "src" / "lib.rs").write_text("pub fn answer() -> i32 { 42 }\n", encoding="utf-8")
            (repo / "new_helper.py").write_text("VALUE = 99\n", encoding="utf-8")
            (repo / ".env.local").write_text("SECRET_TOKEN=do-not-sync\n", encoding="utf-8")
            (repo / "private.jar").write_bytes(b"PK\x03\x04fakejar")
            (repo / "target").mkdir()
            (repo / "target" / "huge.bin").write_bytes(b"0" * 1024)

            identity = port_queue._worktree_identity(repo, plan_sha256=None)
            delta = port_delta.pack_delta(repo)
            self.assertEqual((delta["base_commit"], delta["input_sig"]), identity)
            untracked_paths = [e["path"] for e in delta["untracked"]]
            self.assertIn("new_helper.py", untracked_paths)
            self.assertNotIn(".env.local", untracked_paths)
            self.assertNotIn("private.jar", untracked_paths)
            self.assertNotIn("target/huge.bin", untracked_paths)

            # Execute remotely against a local bare mirror simulating modal_worker.
            mirror_dir = base / "mirror"
            cargo_dir = base / "cargo-vol"
            stock_dir = base / "stock-vol"

            remote_script = (
                "import json, pathlib, new_helper; "
                "txt = pathlib.Path('src/lib.rs').read_text(); "
                "assert '42' in txt and new_helper.VALUE == 99; "
                "assert not pathlib.Path('.env.local').exists(); "
                "out = pathlib.Path('run/importer-cohorts/' + 'a' * 64); "
                "out.mkdir(parents=True, exist_ok=True); "
                "(out / 'result.json').write_text(json.dumps({'status': 'passed', 'answer': 42})); "
                "print(json.dumps({'verified': True, 'val': new_helper.VALUE}))"
            )
            payload = {
                "cmd": [sys.executable, "-c", remote_script],
                "rel_cwd": ".",
                "kind": "native",
                "crates": ["demo"],
                "env": {},
                "timeout_s": 30,
                "repo_url": str(repo),
                "delta": delta,
            }
            resp = modal_worker.execute_remote_job(
                payload,
                repo_mirror_dir=mirror_dir,
                cargo_cache_dir=cargo_dir,
                stock_assets_dir=stock_dir,
            )
            self.assertEqual(resp["exit_code"], 0, resp)
            self.assertFalse(resp["timed_out"])
            self.assertEqual(resp["parsed_json"], {"verified": True, "val": 99})
            self.assertEqual(len(resp["receipts"]), 1)

            # Write back receipts to the local checkout and verify exact file path & contents.
            written = port_delta.writeback_receipts(repo, resp["receipts"])
            expected_rel = f"run/importer-cohorts/{'a' * 64}/result.json"
            self.assertEqual(written, [expected_rel])
            local_rcpt = json.loads((repo / expected_rel).read_text(encoding="utf-8"))
            self.assertEqual(local_rcpt, {"status": "passed", "answer": 42})

            # Reject receipt writeback attempting path traversal or writing outside run/.
            with self.assertRaisesRegex(ValueError, "outside allowed receipt paths"):
                port_delta.writeback_receipts(repo, [{"path": "src/lib.rs", "sha256": "0" * 64, "data_b64": ""}])

    def test_receipt_inventory_never_traverses_linked_directories(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root, outside = base / "checkout", base / "outside"
            root.mkdir()
            (outside / "importer-cohorts").mkdir(parents=True)
            (outside / "native-batches").mkdir()
            foreign = outside / "importer-cohorts" / "result.json"
            foreign.write_bytes(b'{"inert":"outside"}')
            (outside / "native-batches" / "report.json").write_bytes(b'{"inert":"outside"}')

            def link(path, target, *, directory=True):
                try:
                    path.symlink_to(target, target_is_directory=directory)
                except (OSError, NotImplementedError):
                    self.skipTest("symlinks are not supported in this fixture")

            original_iterdir = Path.iterdir
            original_open = Path.open

            def confined_iterdir(path):
                self.assertTrue(path.resolve().is_relative_to(root), path)
                return original_iterdir(path)

            def confined_open(path, *args, **kwargs):
                self.assertTrue(path.resolve().is_relative_to(root), path)
                return original_open(path, *args, **kwargs)

            run = root / "run"
            link(run, outside)
            with (mock.patch.object(Path, "iterdir", autospec=True, side_effect=confined_iterdir),
                  mock.patch.object(Path, "open", autospec=True, side_effect=confined_open)):
                self.assertEqual(port_delta.snapshot_receipt_mtimes(root), {})
                self.assertEqual(port_delta.collect_receipts_with_stats(root), ([], 0))

            run.unlink()
            run.mkdir()
            link(run / "importer-cohorts", outside / "importer-cohorts")
            valid = run / "native-batches"
            valid.mkdir()
            link(valid / "linked-dir", outside / "native-batches")
            link(valid / "linked.result.json", foreign, directory=False)
            ordinary = valid / "result.json"
            ordinary.write_bytes(b'{"ok":true}')
            old = port_delta.snapshot_receipt_mtimes(root)
            self.assertEqual(set(old), {"run/native-batches/result.json"})
            with (mock.patch.object(Path, "iterdir", autospec=True, side_effect=confined_iterdir),
                  mock.patch.object(Path, "open", autospec=True, side_effect=confined_open)):
                self.assertEqual(port_delta.snapshot_receipt_mtimes(root), old)
                self.assertEqual(port_delta.collect_receipts_with_stats(root, old), ([], 0))
                kept, dropped = port_delta.collect_receipts_with_stats(root)
            self.assertEqual(dropped, 0)
            self.assertEqual([row["path"] for row in kept], ["run/native-batches/result.json"])
            self.assertEqual(kept[0]["sha256"], hashlib.sha256(b'{"ok":true}').hexdigest())
            self.assertEqual(foreign.read_bytes(), b'{"inert":"outside"}')

    def test_receipts_require_regular_single_link_leaves(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root, outside = base / "checkout", base / "outside"
            receipts = root / "run" / "importer-cohorts"
            receipts.mkdir(parents=True)
            outside.mkdir()
            foreign = outside / "inert.json"
            foreign.write_bytes(b'{"inert":"alias"}')
            alias = receipts / "report.json"
            try:
                os.link(foreign, alias)
            except (OSError, NotImplementedError):
                self.skipTest("hardlinks are not supported in this fixture")
            if hasattr(os, "mkfifo"):
                os.mkfifo(receipts / "never-open.log")
            ordinary = receipts / "state.json"
            ordinary.write_bytes(b'{"state":1}')
            nested = receipts / "aaa"
            nested.mkdir()
            first = nested / "result.json"
            first.write_bytes(b"{}")
            log = receipts / "zzz.log"
            log.write_bytes(b"123456789")
            original_open = Path.open

            def only_ordinary(path, *args, **kwargs):
                self.assertIn(path, (first, ordinary, log))
                return original_open(path, *args, **kwargs)

            with mock.patch.object(Path, "open", autospec=True, side_effect=only_ordinary):
                snap = port_delta.snapshot_receipt_mtimes(root)
                self.assertEqual(set(snap), {
                    "run/importer-cohorts/aaa/result.json", "run/importer-cohorts/state.json",
                    "run/importer-cohorts/zzz.log",
                })
                self.assertEqual(port_delta.collect_receipts_with_stats(root, snap), ([], 0))
                kept, dropped = port_delta.collect_receipts_with_stats(root, max_log_tail_bytes=4)
                small, limited = port_delta.collect_receipts_with_stats(
                    root, max_total_bytes=2, max_log_tail_bytes=4)
            self.assertEqual(dropped, 0)
            self.assertEqual([row["path"] for row in kept], sorted(snap))
            self.assertEqual([row["sha256"] for row in kept], [
                hashlib.sha256(raw).hexdigest() for raw in (b"{}", b'{"state":1}', b"6789")
            ])
            self.assertEqual([row["truncated"] for row in kept], [False, False, True])
            self.assertEqual([row["path"] for row in small], ["run/importer-cohorts/aaa/result.json"])
            self.assertEqual(limited, 2)
            self.assertEqual(foreign.read_bytes(), b'{"inert":"alias"}')

            # Simulate a Windows reparse bit independently of whether this
            # runner can create actual junctions.
            reparse_dir = receipts / "reparse-dir"
            reparse_dir.mkdir()
            (reparse_dir / "report.json").write_bytes(b"{}")
            reparse_leaf = receipts / "result.json"
            reparse_leaf.write_bytes(b"{}")
            original_lstat, original_iterdir = Path.lstat, Path.iterdir

            def reparse_lstat(path):
                info = original_lstat(path)
                if path in (reparse_dir, reparse_leaf):
                    return mock.Mock(st_mode=info.st_mode, st_file_attributes=0x400)
                return info

            def no_reparse_dir(path):
                self.assertNotEqual(path, reparse_dir)
                return original_iterdir(path)

            with (mock.patch.object(port_delta.stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400, create=True),
                  mock.patch.object(Path, "lstat", autospec=True, side_effect=reparse_lstat),
                  mock.patch.object(Path, "iterdir", autospec=True, side_effect=no_reparse_dir),
                  mock.patch.object(Path, "open", autospec=True, side_effect=only_ordinary)):
                self.assertEqual(port_delta.snapshot_receipt_mtimes(root), snap)
                self.assertEqual(port_delta.collect_receipts_with_stats(root, snap), ([], 0))

    def test_exact_receipt_reads_only_independently_pinned_complete_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            directory = root / "external-readback" / "stages"
            directory.mkdir(parents=True)
            empty = directory / "cargo-version.stderr"
            empty.touch()
            large = directory / "source-receipt.json"
            body = (b"0123456789abcdef" * 64_000)[:1_015_989]
            large.write_bytes(body)
            self.assertEqual(len(body), 1_015_989)

            def read(path, expected, bound):
                return port_delta.read_exact_receipt(
                    root, path.relative_to(root).as_posix(),
                    expected_bytes=len(expected),
                    expected_sha256=hashlib.sha256(expected).hexdigest(),
                    max_bytes=bound,
                )

            self.assertEqual(read(empty, b"", 0), b"")
            self.assertEqual(read(large, body, len(body)), body)
            with self.assertRaisesRegex(ValueError, "invalid exact receipt byte/hash pin"):
                read(large, body, 1_000_000)
            with self.assertRaisesRegex(ValueError, "content pin mismatch"):
                read(large, b"A" * len(body), len(body))
            with self.assertRaisesRegex(ValueError, "pinned-size"):
                read(large, body[:-1], len(body))
            with self.assertRaisesRegex(ValueError, "content pin mismatch"):
                port_delta.read_exact_receipt(
                    root, empty.relative_to(root).as_posix(),
                    expected_bytes=0, expected_sha256="0" * 64, max_bytes=0,
                )

            rel = empty.relative_to(root).as_posix()
            for n, digest, bound in (
                (-1, hashlib.sha256(b"").hexdigest(), 0),
                (False, hashlib.sha256(b"").hexdigest(), 0),
                (0, "invalid", 0),
                (0, hashlib.sha256(b"").hexdigest(), False),
                (0, hashlib.sha256(b"").hexdigest(), port_delta.DEFAULT_MAX_RECEIPT_BYTES + 1),
            ):
                with self.subTest(n=n, digest=digest, bound=bound):
                    with self.assertRaisesRegex(ValueError, "invalid exact receipt byte/hash pin"):
                        port_delta.read_exact_receipt(
                            root, rel, expected_bytes=n,
                            expected_sha256=digest, max_bytes=bound,
                        )

    def test_exact_receipt_rejects_unsafe_paths_and_stable_aliases_before_open(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root = base / "root"
            root.mkdir()
            actual = root / "ordinary"
            actual.mkdir()
            leaf = actual / "receipt.json"
            leaf.write_bytes(b"{}")
            outside = base / "outside"
            outside.mkdir()
            foreign = outside / "receipt.json"
            foreign.write_bytes(b"{}")

            def read(relative, *, selected_root=root):
                return port_delta.read_exact_receipt(
                    selected_root, relative, expected_bytes=2,
                    expected_sha256=hashlib.sha256(b"{}").hexdigest(), max_bytes=2,
                )

            with mock.patch.object(port_delta.os, "open", side_effect=AssertionError("unexpected open")):
                for relative in (
                    "ordinary/../ordinary/receipt.json", "/absolute", "ordinary//receipt.json",
                    "ordinary/./receipt.json", "ordinary\\receipt.json", "ordinary/receipt.json.",
                    "ordinary/receipt.json ", "ordinary/receipt.json\0",
                    "ordinary/missing.json", "ordinary",
                ):
                    with self.subTest(relative=relative), self.assertRaises(ValueError):
                        read(relative)
                with self.assertRaises(ValueError):
                    read("ordinary/receipt.json", selected_root=Path("."))
                if hasattr(os, "mkfifo"):
                    os.mkfifo(root / "fifo")
                    with self.assertRaises(ValueError):
                        read("fifo")

            alias = root / "hardlink.json"
            try:
                os.link(foreign, alias)
            except (OSError, NotImplementedError):
                alias = None
            leaf_alias, directory_alias = root / "symlink.json", root / "linked-directory"
            try:
                leaf_alias.symlink_to(foreign)
                directory_alias.symlink_to(outside, target_is_directory=True)
            except (OSError, NotImplementedError):
                pass
            with mock.patch.object(port_delta.os, "open", side_effect=AssertionError("unexpected open")):
                if alias is not None:
                    with self.assertRaises(ValueError):
                        read(alias.name)
                if leaf_alias.is_symlink():
                    with self.assertRaises(ValueError):
                        read(leaf_alias.name)
                if directory_alias.is_symlink():
                    with self.assertRaises(ValueError):
                        read("linked-directory/receipt.json")
                    with self.assertRaises(ValueError):
                        read("receipt.json", selected_root=directory_alias)
            self.assertEqual(read("ordinary/receipt.json"), b"{}")
            self.assertEqual(foreign.read_bytes(), b"{}")

    def test_exact_receipt_rejects_different_opened_descriptor_before_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            selected, other = root / "selected.json", root / "other.json"
            selected.write_bytes(b"{}")
            other.write_bytes(b"{}")
            original_open = os.open

            def substitute(path, flags):
                self.assertEqual(path, selected)
                return original_open(other, flags)

            with (
                mock.patch.object(port_delta.os, "open", side_effect=substitute),
                self.assertRaisesRegex(ValueError, "identity changed before read"),
            ):
                port_delta.read_exact_receipt(
                    root, selected.name, expected_bytes=2,
                    expected_sha256=hashlib.sha256(b"{}").hexdigest(), max_bytes=2,
                )

    def test_exact_receipt_windows_ctime_uses_stable_per_api_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            leaf = root / "pinned.stdout"
            body = b"actual receipt\n"
            leaf.write_bytes(body)
            path_lstat = port_delta._receipt_lstat
            fd_stat = os.fstat
            birth, change = 1798542225252607900, 1798542225253198100

            def observed(info, ctime, birthtime, shift=0):
                return mock.Mock(
                    st_dev=info.st_dev, st_ino=info.st_ino + shift,
                    st_mode=info.st_mode, st_nlink=info.st_nlink,
                    st_size=info.st_size, st_mtime_ns=info.st_mtime_ns,
                    st_ctime_ns=ctime, st_birthtime_ns=birthtime,
                )

            def read(windows, *, path_times=(birth, birth), fd_times=(change, change),
                     fd_birth=birth, path_birth=birth, shift=0):
                path_calls, fd_calls = iter(path_times), iter(fd_times)

                def path_info(path):
                    info = path_lstat(path)
                    if path != leaf:
                        return info
                    return observed(info, next(path_calls), path_birth)

                def fd_info(fd):
                    return observed(fd_stat(fd), next(fd_calls), fd_birth, shift)

                with (
                    mock.patch.object(port_delta, "_RECEIPT_WINDOWS", windows),
                    mock.patch.object(port_delta, "_receipt_lstat", side_effect=path_info),
                    mock.patch.object(port_delta.os, "fstat", side_effect=fd_info),
                ):
                    return port_delta.read_exact_receipt(
                        root, leaf.name, expected_bytes=len(body),
                        expected_sha256=hashlib.sha256(body).hexdigest(), max_bytes=len(body),
                    )

            self.assertEqual(read(True), body)
            for windows, kwargs, message in (
                (False, {}, "identity changed before read"),
                (True, {"fd_birth": birth + 1}, "identity changed before read"),
                (True, {"path_birth": None, "fd_birth": None}, "identity changed before read"),
                (True, {"path_times": (birth + 1, birth + 1)}, "identity changed before read"),
                (True, {"shift": 1}, "identity changed before read"),
                (True, {"fd_times": (change, change + 1)}, "identity changed during read"),
                (True, {"path_times": (birth, birth + 1)}, "path identity changed during read"),
            ):
                with self.subTest(windows=windows, kwargs=kwargs), self.assertRaisesRegex(ValueError, message):
                    read(windows, **kwargs)

    def test_receipt_collection_reads_only_the_admitted_descriptor_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            receipts = root / "run" / "native-batches"
            receipts.mkdir(parents=True)
            first = receipts / "a.result.json"
            first.write_bytes(b"{}")
            log = receipts / "b.log"
            # A sparse file demonstrates a large logical receipt without
            # constructing a large in-memory fixture.
            prefix_size = 1 << 20
            with log.open("wb") as stream:
                stream.seek(prefix_size)
                stream.write(b"abcdefgh")
            oversize = receipts / "c.result.json"
            with oversize.open("wb") as stream:
                stream.seek(prefix_size)
                stream.write(b"x")
            other_log = receipts / "d.log"
            other_log.write_bytes(b"0123456789")
            empty = receipts / "e.log"
            empty.touch()

            paths = (first, log, oversize, other_log, empty)
            events = {}
            original_open = Path.open

            class Observe:
                def __init__(self, path, stream):
                    self.path, self.stream = path, stream

                def __enter__(self):
                    self.stream.__enter__()
                    return self

                def __exit__(self, *args):
                    return self.stream.__exit__(*args)

                def seek(self, offset, whence):
                    events[self.path].append(("seek", offset, whence))
                    return self.stream.seek(offset, whence)

                def read(self, size):
                    self_case.assertGreaterEqual(size, 0)
                    self_case.assertLessEqual(size, 7)
                    events[self.path].append(("read", size))
                    return self.stream.read(size)

            self_case = self

            def observe_open(path, mode):
                self.assertIn(path, paths)
                self.assertEqual(mode, "rb")
                self.assertNotIn(path, events)
                events[path] = []
                return Observe(path, original_open(path, mode))

            def contents(rows):
                return [gzip.decompress(base64.b64decode(row["data_b64"])) for row in rows]

            end = ("seek", 0, os.SEEK_END)
            with (mock.patch.object(Path, "read_bytes", side_effect=AssertionError("whole receipt read")),
                  mock.patch.object(Path, "open", autospec=True, side_effect=observe_open)):
                rows, dropped = port_delta.collect_receipts_with_stats(
                    root, max_total_bytes=6, max_log_tail_bytes=4)
                self.assertEqual([row["path"] for row in rows], [
                    "run/native-batches/a.result.json", "run/native-batches/b.log",
                    "run/native-batches/e.log",
                ])
                self.assertEqual(contents(rows), [b"{}", b"efgh", b""])
                self.assertEqual([row["truncated"] for row in rows], [False, True, False])
                self.assertEqual([row["sha256"] for row in rows], [
                    hashlib.sha256(raw).hexdigest() for raw in contents(rows)
                ])
                self.assertEqual(dropped, 2)
                self.assertEqual(events, {
                    first: [end, ("seek", 0, os.SEEK_SET), ("read", 7)],
                    log: [end, ("seek", prefix_size + 4, os.SEEK_SET), ("read", 4)],
                    oversize: [end],
                    other_log: [end],
                    empty: [end, ("seek", 0, os.SEEK_SET), ("read", 0)],
                })

                events.clear()
                boundary, dropped = port_delta.collect_receipts_with_stats(
                    root, max_total_bytes=2, max_log_tail_bytes=4)
                self.assertEqual([row["path"] for row in boundary], [
                    "run/native-batches/a.result.json", "run/native-batches/e.log",
                ])
                self.assertEqual(contents(boundary), [b"{}", b""])
                self.assertEqual(dropped, 3)
                self.assertEqual(events, {
                    first: [end, ("seek", 0, os.SEEK_SET), ("read", 3)],
                    log: [end],
                    oversize: [end],
                    other_log: [end],
                    empty: [end, ("seek", 0, os.SEEK_SET), ("read", 0)],
                })

                events.clear()
                zero, dropped = port_delta.collect_receipts_with_stats(
                    root, max_total_bytes=0, max_log_tail_bytes=0)
                self.assertEqual([row["path"] for row in zero], [
                    "run/native-batches/b.log", "run/native-batches/d.log",
                    "run/native-batches/e.log",
                ])
                self.assertEqual(contents(zero), [b"", b"", b""])
                self.assertEqual([row["truncated"] for row in zero], [True, True, False])
                self.assertEqual(dropped, 2)
                self.assertEqual(events, {
                    first: [end],
                    log: [end, ("seek", prefix_size + 8, os.SEEK_SET), ("read", 0)],
                    oversize: [end],
                    other_log: [end, ("seek", 10, os.SEEK_SET), ("read", 0)],
                    empty: [end, ("seek", 0, os.SEEK_SET), ("read", 0)],
                })

                events.clear()
                for total, tail in ((-1, 4), (6, -1), (True, 4), (6, 1.5)):
                    with self.subTest(total=total, tail=tail):
                        with self.assertRaisesRegex(ValueError, "nonnegative integers"):
                            port_delta.collect_receipts_with_stats(
                                root, max_total_bytes=total, max_log_tail_bytes=tail)
                self.assertEqual(events, {})

            # A modeled size/read mismatch exercises the extra-byte refusal,
            # without changing a live file or claiming race-free custody.
            modeled = mock.MagicMock()
            modeled.__enter__.return_value = modeled
            modeled.seek.side_effect = [2, 0]
            modeled.read.return_value = b"123"
            with mock.patch.object(Path, "open", autospec=True, return_value=modeled):
                self.assertIsNone(port_delta._read_receipt(first, log=False, remaining=2, tail=4))
            modeled.read.assert_called_once_with(3)

    def receipt_row(self, rel, raw):
        return {
            "path": rel,
            "sha256": hashlib.sha256(raw).hexdigest(),
            "truncated": False,
            "data_b64": base64.b64encode(gzip.compress(raw, compresslevel=6)).decode("ascii"),
        }

    def test_writeback_bounds_expanded_receipt_and_log_at_sender_defaults(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            prefix = "run/native-batches/"
            path, log_path = prefix + "result.json", prefix + "tail.log"
            receipt_cap = port_delta.DEFAULT_MAX_RECEIPT_BYTES
            tail_cap = port_delta.DEFAULT_MAX_LOG_TAIL_BYTES
            self.assertEqual((receipt_cap, tail_cap), (8 << 20, 256 << 10))
            raw = b"x" * receipt_cap
            tail = b"l" * tail_cap
            original_read = gzip.GzipFile.read
            observed = []

            def bounded_read(source, size):
                observed.append(size)
                self.assertGreaterEqual(size, 0)
                self.assertLessEqual(size, receipt_cap + 1)
                return original_read(source, size)

            def file_digest(dest):
                with dest.open("rb") as stream:
                    return hashlib.file_digest(stream, "sha256").hexdigest()

            with mock.patch.object(gzip.GzipFile, "read", autospec=True, side_effect=bounded_read):
                self.assertEqual(port_delta.writeback_receipts(root, [self.receipt_row(path, raw)]), [path])
                self.assertEqual(port_delta.writeback_receipts(
                    root, [self.receipt_row(log_path, tail)]), [log_path])
                self.assertEqual(observed, [receipt_cap + 1, tail_cap + 1])
                self.assertEqual((root / path).stat().st_size, receipt_cap)
                self.assertEqual((root / log_path).read_bytes(), tail)
                self.assertEqual(file_digest(root / path), hashlib.sha256(raw).hexdigest())
                observed.clear()
                # Correct digests do not authorize expansion beyond either
                # cap. These attempts cannot even create a writeback temp.
                with mock.patch.object(port_delta.tempfile, "mkstemp", side_effect=AssertionError("writeback")):
                    for rel, excessive in ((path, raw + b"!!"), (log_path, tail + b"!")):
                        with self.subTest(path=rel):
                            with self.assertRaisesRegex(ValueError, "expanded receipt exceeds"):
                                port_delta.writeback_receipts(root, [self.receipt_row(rel, excessive)])
                self.assertEqual(observed, [receipt_cap + 1, tail_cap + 1])
            self.assertEqual(file_digest(root / path), hashlib.sha256(raw).hexdigest())
            self.assertEqual((root / log_path).read_bytes(), tail)

    def test_writeback_aggregate_refusal_retains_prior_sequential_write_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            prefix = "run/importer-cohorts/"
            first, second, log = prefix + "a.result.json", prefix + "b.result.json", prefix + "c.log"
            (root / second).parent.mkdir(parents=True)
            (root / second).write_bytes(b"old")
            (root / log).write_bytes(b"log")
            original_read = gzip.GzipFile.read
            observed = []

            def bounded_read(source, size):
                observed.append(size)
                return original_read(source, size)

            with (mock.patch.object(port_delta, "DEFAULT_MAX_RECEIPT_BYTES", 8),
                  mock.patch.object(port_delta, "DEFAULT_MAX_LOG_TAIL_BYTES", 4),
                  mock.patch.object(gzip.GzipFile, "read", autospec=True, side_effect=bounded_read)):
                # A later over-budget entry must not replace its local file;
                # earlier per-file atomic writes intentionally remain.
                with self.assertRaisesRegex(ValueError, "expanded receipt exceeds"):
                    port_delta.writeback_receipts(root, [
                        self.receipt_row(first, b"12345"), self.receipt_row(second, b"6789"),
                    ])
                self.assertEqual(observed, [9, 4])
                self.assertEqual((root / first).read_bytes(), b"12345")
                self.assertEqual((root / second).read_bytes(), b"old")
                observed.clear()
                with self.assertRaisesRegex(ValueError, "expanded receipt exceeds"):
                    port_delta.writeback_receipts(root, [
                        self.receipt_row(first, b"ABCDE"), self.receipt_row(log, b"1234"),
                    ])
                self.assertEqual(observed, [9, 4])
                self.assertEqual((root / first).read_bytes(), b"ABCDE")
                self.assertEqual((root / log).read_bytes(), b"log")
                observed.clear()
                self.assertEqual(port_delta.writeback_receipts(root, [
                    self.receipt_row(first, b"abcde"), self.receipt_row(second, b"123"),
                    self.receipt_row(log, b""),
                ]), [first, second, log])
                self.assertEqual(observed, [9, 4, 1])
                self.assertEqual([(root / path).read_bytes() for path in (first, second, log)],
                                 [b"abcde", b"123", b""])

                wrong_digest = self.receipt_row(second, b"x")
                wrong_digest["sha256"] = "0" * 64
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    port_delta.writeback_receipts(root, [wrong_digest])
                broken = self.receipt_row(second, b"x")
                payload = bytearray(base64.b64decode(broken["data_b64"]))
                payload[-8] ^= 1  # Invalid gzip CRC, also in budget.
                broken["data_b64"] = base64.b64encode(payload).decode("ascii")
                with self.assertRaises(gzip.BadGzipFile):
                    port_delta.writeback_receipts(root, [broken])
                self.assertEqual((root / second).read_bytes(), b"123")

    def test_writeback_rejects_linked_ancestry_and_leaf_before_decoding(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root, outside = base / "checkout", base / "outside"
            root.mkdir()
            outside_prefix = outside / "importer-cohorts"
            outside_prefix.mkdir(parents=True)
            foreign = outside_prefix / "result.json"
            foreign.write_bytes(b"separate inert file")
            rel = "run/importer-cohorts/result.json"
            row = self.receipt_row(rel, b"replacement")

            def link(path, target, *, directory=True):
                try:
                    path.symlink_to(target, target_is_directory=directory)
                except (OSError, NotImplementedError):
                    self.skipTest("symlinks are not supported in this fixture")

            def reject():
                with (mock.patch.object(port_delta.gzip, "GzipFile", side_effect=AssertionError("decode")),
                      mock.patch.object(Path, "mkdir", side_effect=AssertionError("mkdir")),
                      mock.patch.object(port_delta.tempfile, "mkstemp", side_effect=AssertionError("temp"))):
                    with self.assertRaisesRegex(ValueError, "symlink or reparse"):
                        port_delta.writeback_receipts(root, [row])

            run = root / "run"
            link(run, outside)
            reject()
            run.unlink()
            run.mkdir()
            prefix = run / "importer-cohorts"
            link(prefix, outside_prefix)
            reject()
            prefix.unlink()
            prefix.mkdir()
            leaf = prefix / "result.json"
            link(leaf, foreign, directory=False)
            reject()
            self.assertTrue(leaf.is_symlink())
            self.assertEqual(foreign.read_bytes(), b"separate inert file")

    def test_writeback_refuses_stable_reparse_and_wrong_existing_shapes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            prefix = root / "run" / "native-batches"
            prefix.mkdir(parents=True)
            leaf = prefix / "result.json"
            leaf.write_bytes(b"ordinary prior")
            row = self.receipt_row("run/native-batches/result.json", b"replacement")
            original_lstat = Path.lstat

            def reject_before_side_effects(expected):
                with (mock.patch.object(port_delta.gzip, "GzipFile", side_effect=AssertionError("decode")),
                      mock.patch.object(Path, "mkdir", side_effect=AssertionError("mkdir")),
                      mock.patch.object(port_delta.tempfile, "mkstemp", side_effect=AssertionError("temp"))):
                    with self.assertRaisesRegex(ValueError, expected):
                        port_delta.writeback_receipts(root, [row])

            # Simulate a Windows junction-like directory and a reparse file
            # without following them or requiring actual Windows privileges.
            for redirected in (root / "run", prefix, leaf):
                def lstat(path):
                    if path != redirected and path.is_relative_to(redirected):
                        raise AssertionError("looked beneath redirected component")
                    info = original_lstat(path)
                    if path == redirected:
                        return mock.Mock(st_mode=info.st_mode, st_file_attributes=0x400)
                    return info

                with (self.subTest(redirected=redirected),
                      mock.patch.object(port_delta.stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400, create=True),
                      mock.patch.object(Path, "lstat", autospec=True, side_effect=lstat)):
                    reject_before_side_effects("symlink or reparse")
            self.assertEqual(leaf.read_bytes(), b"ordinary prior")

            leaf.unlink()
            leaf.mkdir()
            sentinel = leaf / "owned"
            sentinel.write_bytes(b"directory prior")
            reject_before_side_effects("nonregular")
            self.assertEqual(sentinel.read_bytes(), b"directory prior")
            sentinel.unlink()
            leaf.rmdir()

            if hasattr(os, "mkfifo"):
                os.mkfifo(leaf)
                reject_before_side_effects("nonregular")
                leaf.unlink()
            prefix.rmdir()
            prefix.write_bytes(b"not a directory")
            reject_before_side_effects("non-directory")
            self.assertEqual(prefix.read_bytes(), b"not a directory")

    def test_writeback_keeps_ordinary_creation_and_local_atomic_replacement(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root, outside = base / "checkout", base / "outside"
            root.mkdir()
            outside.mkdir()
            rel = "run/importer-cohorts/sub/result.json"
            dest = root / rel
            self.assertEqual(port_delta.writeback_receipts(root, [self.receipt_row(rel, b"one")]), [rel])
            self.assertEqual(dest.read_bytes(), b"one")
            self.assertEqual(port_delta.writeback_receipts(root, [self.receipt_row(rel, b"two")]), [rel])
            self.assertEqual(dest.read_bytes(), b"two")

            # Atomic replacement of a file name need not reject a hardlink:
            # it creates a new inode rather than writing through the old one.
            other = outside / "owned.json"
            other.write_bytes(b"other link")
            dest.unlink()
            try:
                os.link(other, dest)
            except (OSError, NotImplementedError):
                self.skipTest("hardlinks are not supported in this fixture")
            self.assertEqual(port_delta.writeback_receipts(root, [self.receipt_row(rel, b"new link")]), [rel])
            self.assertEqual(dest.read_bytes(), b"new link")
            self.assertEqual(other.read_bytes(), b"other link")
            self.assertFalse(os.path.samestat(dest.stat(), other.stat()))

    def test_delta_source_custody_uses_owned_git_fixture(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_delta_source_custody)

    def _exercise_delta_source_custody(self, base):
        repo = _make_git_repo(base)
        outside = base / "separate"
        outside.mkdir()
        outside_file = outside / "inert.json"
        outside_file.write_bytes(b'{"tasks":[]}')
        ordinary = repo / "ordinary.py"
        ordinary.write_bytes(b"OWNED = True\n")
        cache = repo / "cache"
        cache.mkdir()
        manifest = cache / "manifest.json"
        manifest.write_bytes(b"{}")
        plan = cache / "cohort.json"
        plan.write_text(json.dumps({"tasks": [{"manifest": {"path": str(manifest)}}]}), encoding="utf-8")
        pool = object.__new__(modal_proxy.ModalAccountPool)
        expected = ["cache/cohort.json", "cache/manifest.json"]
        self.assertEqual(pool._collect_cohort_stage_paths(repo, repo, [], str(plan)), expected)
        delta = port_delta.pack_delta(repo, extra_stage_paths=expected + ["cache/missing.json"])
        self.assertEqual([row["path"] for row in delta["untracked"]], ["ordinary.py"])
        self.assertEqual([row["path"] for row in delta["staged_plans"]], expected)
        self.assertEqual([
            gzip.decompress(base64.b64decode(row["data_b64"]))
            for row in delta["untracked"] + delta["staged_plans"]
        ], [ordinary.read_bytes(), plan.read_bytes(), manifest.read_bytes()])

        untracked_alias, staged_alias = repo / "alias.py", cache / "alias.json"
        try:
            os.link(outside_file, untracked_alias)
        except (OSError, NotImplementedError):
            self.skipTest("hardlinks are not supported in this fixture")
        original_read = Path.read_bytes

        def package_read(path):
            # Git identity may hash an untracked alias earlier. This spy
            # specifically guards the later payload byte-read boundary.
            self.assertNotIn(path, (untracked_alias, staged_alias))
            return original_read(path)

        with mock.patch.object(Path, "read_bytes", autospec=True, side_effect=package_read):
            with self.assertRaisesRegex(ValueError, "ambiguous delta source custody"):
                port_delta.pack_delta(repo)
        untracked_alias.unlink()
        os.link(outside_file, staged_alias)
        with mock.patch.object(Path, "read_bytes", autospec=True, side_effect=package_read):
            with self.assertRaisesRegex(ValueError, "ambiguous delta source custody"):
                port_delta.pack_delta(repo, extra_stage_paths=["cache/alias.json"])

        # The plan collector must check the actual selected file custody
        # BEFORE parsing its plan text.
        with mock.patch.object(Path, "open", side_effect=AssertionError("aliased plan open")):
            with self.assertRaisesRegex(ValueError, "ambiguous delta source custody"):
                pool._collect_cohort_stage_paths(repo, repo, [], str(staged_alias))
        plan.write_text(json.dumps({"tasks": [{"manifest": str(staged_alias)}]}), encoding="utf-8")
        original_open = Path.open

        def ordinary_plan_open(path, *args, **kwargs):
            self.assertEqual(path, plan)
            return original_open(path, *args, **kwargs)

        with mock.patch.object(Path, "open", autospec=True, side_effect=ordinary_plan_open):
            with self.assertRaisesRegex(ValueError, "ambiguous delta source custody"):
                pool._collect_cohort_stage_paths(repo, repo, [], str(plan))
        self.assertEqual(outside_file.read_bytes(), b'{"tasks":[]}')

    def test_delta_source_custody_refuses_stable_redirects_and_preserves_skip(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_delta_source_redirects)

    def _exercise_delta_source_redirects(self, base):
        repo = _make_git_repo(base)
        outside = base / "outside"
        outside.mkdir()
        foreign = outside / "plan.json"
        foreign.write_bytes(b"{}")
        cache = repo / "cache"
        cache.mkdir()
        regular = cache / "plan.json"
        regular.write_bytes(b"{}")

        def link(path, target, *, directory=False):
            try:
                path.symlink_to(target, target_is_directory=directory)
            except (OSError, NotImplementedError):
                self.skipTest("symlinks are not supported in this fixture")

        leaf_link = repo / "linked.py"
        link(leaf_link, foreign)
        delta = port_delta.pack_delta(repo)
        self.assertEqual(delta["untracked"], [])
        self.assertEqual(delta["skipped_untracked_count"], 1)
        link(cache / "linked.json", foreign)
        link(cache / "linked-dir", outside, directory=True)
        original_read = Path.read_bytes

        def no_redirected_bytes(path):
            self.assertNotIn(path, (cache / "linked.json", cache / "linked-dir" / "plan.json"))
            return original_read(path)

        with mock.patch.object(Path, "read_bytes", autospec=True, side_effect=no_redirected_bytes):
            for rel in ("cache/linked.json", "cache/linked-dir/plan.json"):
                with self.subTest(rel=rel), self.assertRaisesRegex(ValueError, "ambiguous delta source custody"):
                    port_delta.pack_delta(repo, extra_stage_paths=[rel])

        # Modeled reparse ancestors or leaves must be refused without
        # enumerating further components or opening the staged file.
        original_lstat = Path.lstat
        for redirected in (cache, regular):
            def lstat(path):
                if path != redirected and path.is_relative_to(redirected):
                    raise AssertionError("examined descendant of redirected component")
                info = original_lstat(path)
                if path == redirected:
                    return mock.Mock(st_mode=info.st_mode, st_file_attributes=0x400)
                return info

            with (self.subTest(redirected=redirected),
                  mock.patch.object(port_delta.stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400, create=True),
                  mock.patch.object(Path, "lstat", autospec=True, side_effect=lstat),
                  mock.patch.object(Path, "read_bytes", side_effect=AssertionError("redirected staged bytes"))):
                with self.assertRaisesRegex(ValueError, "ambiguous delta source custody"):
                    port_delta.pack_delta(repo, extra_stage_paths=["cache/plan.json"])
        clean = port_delta.pack_delta(repo, extra_stage_paths=["cache/plan.json"])
        self.assertEqual([row["path"] for row in clean["staged_plans"]], ["cache/plan.json"])
        self.assertEqual(gzip.decompress(base64.b64decode(clean["staged_plans"][0]["data_b64"])), b"{}")
        self.assertEqual(foreign.read_bytes(), b"{}")

    def test_modal_plan_discovery_enforces_existing_byte_bound_before_reading(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            cache = root / "cache"
            cache.mkdir()
            plan, manifest = cache / "cohort.json", cache / "manifest.json"
            limit = port_delta.DEFAULT_MAX_PLAN_BYTES
            self.assertEqual(limit, 2 << 20)
            start = b'\xef\xbb\xbf{"tasks":[{"manifest":"cache/manifest.json"}],"padding":"'
            end = b'"}'
            exact = start + b"x" * (limit - len(start) - len(end)) + end
            manifest_exact = b"{}" + b" " * (limit - 2)
            plan.write_bytes(exact)
            manifest.write_bytes(manifest_exact)
            pool = object.__new__(modal_proxy.ModalAccountPool)
            original_open = Path.open
            observed = []

            class Observe:
                def __init__(self, stream):
                    self.stream = stream

                def __enter__(self):
                    self.stream.__enter__()
                    return self

                def __exit__(self, *args):
                    return self.stream.__exit__(*args)

                def read(self, amount):
                    observed.append(amount)
                    return self.stream.read(amount)

            def plan_open(path, mode):
                self.assertEqual(path, plan)
                self.assertEqual(mode, "rb")
                return Observe(original_open(path, mode))

            with (mock.patch.object(Path, "read_text", side_effect=AssertionError("unbounded plan read")),
                  mock.patch.object(Path, "open", autospec=True, side_effect=plan_open)):
                self.assertEqual(pool._collect_cohort_stage_paths(root, root, [], str(plan)),
                                 ["cache/cohort.json", "cache/manifest.json"])
            self.assertEqual(observed, [limit + 1])
            observed.clear()

            # Still valid JSON, but beyond the explicit plan staging cap.
            plan.write_bytes(exact + b" ")
            with (mock.patch.object(Path, "open", side_effect=AssertionError("oversized plan open")),
                  mock.patch.object(modal_proxy.json, "loads", side_effect=AssertionError("oversized decode"))):
                with self.assertRaisesRegex(ValueError, "selected staged plan exceeds.*cohort.json"):
                    pool._collect_cohort_stage_paths(root, root, [], str(plan))

            # A referenced manifest is admitted using the same cap before
            # packaging, and discovery never opens its content.
            plan.write_bytes(exact)
            manifest.write_bytes(manifest_exact + b" ")
            with mock.patch.object(Path, "open", autospec=True, side_effect=plan_open):
                with self.assertRaisesRegex(ValueError, "selected staged plan exceeds.*manifest.json"):
                    pool._collect_cohort_stage_paths(root, root, [], str(plan))
            self.assertEqual(observed, [limit + 1])

            # A modeled extra byte after the size observation is refused
            # before decoding. No live concurrent-file claim is made.
            modeled = mock.MagicMock()
            modeled.__enter__.return_value = modeled
            modeled.read.return_value = exact + b" "
            with (mock.patch.object(Path, "open", return_value=modeled),
                  mock.patch.object(modal_proxy.json, "loads", side_effect=AssertionError("oversized decode"))):
                with self.assertRaisesRegex(ValueError, "selected staged plan exceeds.*cohort.json"):
                    pool._collect_cohort_stage_paths(root, root, [], str(plan))
            modeled.read.assert_called_once_with(limit + 1)

            # Keep old valid and malformed small plan parsing behavior.
            manifest.write_bytes(b"{}")
            plan.write_text('{"tasks":[{"manifest":"cache/manifest.json"}]}', encoding="utf-8")
            self.assertEqual(pool._collect_cohort_stage_paths(root, root, [], str(plan)),
                             ["cache/cohort.json", "cache/manifest.json"])
            for invalid in (b"?", b"\xff"):
                plan.write_bytes(invalid)
                self.assertEqual(pool._collect_cohort_stage_paths(root, root, [], str(plan)),
                                 ["cache/cohort.json"])

    def delta_apply_fixture(self, *, diff=b"", files=(), plans=(), subdiffs=()):
        def encoded(raw):
            return base64.b64encode(gzip.compress(raw, compresslevel=6)).decode("ascii")

        def diff_row(raw):
            return {"diff_sha256": hashlib.sha256(raw).hexdigest(),
                    "diff_gz_b64": encoded(raw) if raw else ""}

        def entry(rel, raw):
            return {"path": rel, "sha256": hashlib.sha256(raw).hexdigest(),
                    "data_b64": encoded(raw)}

        return {"schema": 1, "base_commit": "a" * 40, **diff_row(diff),
                "untracked": [entry(rel, raw) for rel, raw in files],
                "staged_plans": [entry(rel, raw) for rel, raw in plans],
                "submodule_diffs": {rel: diff_row(raw) for rel, raw in subdiffs}}

    def test_apply_delta_expansion_caps_and_sequential_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            child = root / "engine"
            child.mkdir()
            (child / ".git").write_bytes(b"owned mocked submodule")
            source = root / "source.py"
            staged = root / "cache" / "plan.json"
            ordinary = self.delta_apply_fixture(
                diff=b"ab", files=[("source.py", b"1234")], plans=[("cache/plan.json", b"{}")],
                subdiffs=[("engine", b"xy")],
            )
            self.assertEqual((port_delta.DEFAULT_MAX_DELTA_BYTES, port_delta.DEFAULT_MAX_FILE_BYTES,
                              port_delta.DEFAULT_MAX_PLAN_BYTES), (16 << 20, 4 << 20, 2 << 20))
            applied, observed = [], []
            original_read = gzip.GzipFile.read

            def fake_git(where, *args, input_bytes=None):
                if args == ("rev-parse", "--verify", "HEAD"):
                    self.assertEqual(where, root)
                    return subprocess.CompletedProcess(args, 0, stdout=b"a" * 40, stderr=b"")
                self.assertEqual(args, ("apply", "--binary", "--whitespace=nowarn"))
                self.assertIn(where, (root, child))
                applied.append((where, input_bytes))
                return subprocess.CompletedProcess(args, 0, stdout=b"", stderr=b"")

            def bounded_read(stream, size):
                self.assertGreaterEqual(size, 1)
                self.assertLessEqual(size, 11)
                observed.append(size)
                return original_read(stream, size)

            with (mock.patch.object(port_delta, "DEFAULT_MAX_DELTA_BYTES", 10),
                  mock.patch.object(port_delta, "DEFAULT_MAX_FILE_BYTES", 4),
                  mock.patch.object(port_delta, "DEFAULT_MAX_PLAN_BYTES", 2),
                  mock.patch.object(port_delta, "_git", side_effect=fake_git),
                  mock.patch.object(gzip.GzipFile, "read", autospec=True, side_effect=bounded_read)):
                result = port_delta.apply_delta(root, ordinary)
                self.assertEqual(result, {"base_commit": "a" * 40, "applied_diff_bytes": 2,
                                         "untracked_written": 1, "staged_plans_written": 1,
                                         "submodule_diffs_applied": 1})
                self.assertEqual(applied, [(root, b"ab"), (child, b"xy")])
                self.assertEqual(observed, [11, 5, 3, 3])
                self.assertEqual(source.read_bytes(), b"1234")
                self.assertEqual(staged.read_bytes(), b"{}")

                # Each oversize entry is rejected before its own write/apply
                # even though its declared SHA matches the full payload.
                for payload, label, reads in (
                    (self.delta_apply_fixture(diff=b"x" * 11), "root diff", [11]),
                    (self.delta_apply_fixture(files=[("source.py", b"12345")]), "untracked file", [5]),
                    (self.delta_apply_fixture(plans=[("cache/plan.json", b"123")]), "staged plan", [3]),
                    (self.delta_apply_fixture(subdiffs=[("engine", b"x" * 11)]), "submodule diff", [11]),
                ):
                    with self.subTest(label=label):
                        applied.clear()
                        observed.clear()
                        with self.assertRaisesRegex(ValueError, "expanded delta exceeds.*" + label):
                            port_delta.apply_delta(root, payload)
                        self.assertEqual(applied, [])
                        self.assertEqual(observed, reads)
                        self.assertEqual(source.read_bytes(), b"1234")
                        self.assertEqual(staged.read_bytes(), b"{}")

                # Aggregate exhaustion before a later submodule diff retains
                # the existing partial-apply order, not whole-delta rollback.
                applied.clear()
                observed.clear()
                payload = self.delta_apply_fixture(
                    diff=b"abc", files=[("source.py", b"abcd")], plans=[("cache/plan.json", b"[]")],
                    subdiffs=[("engine", b"xy")],
                )
                with self.assertRaisesRegex(ValueError, "expanded delta exceeds.*submodule diff"):
                    port_delta.apply_delta(root, payload)
                self.assertEqual(observed, [11, 5, 3, 2])
                self.assertEqual(applied, [(root, b"abc")])
                self.assertEqual(source.read_bytes(), b"abcd")
                self.assertEqual(staged.read_bytes(), b"[]")

                applied.clear()
                observed.clear()
                payload = self.delta_apply_fixture(diff=b"x" * 8, files=[("source.py", b"123")])
                with self.assertRaisesRegex(ValueError, "expanded delta exceeds.*untracked file"):
                    port_delta.apply_delta(root, payload)
                self.assertEqual(observed, [11, 3])
                self.assertEqual(applied, [(root, b"x" * 8)])
                self.assertEqual(source.read_bytes(), b"abcd")

                applied.clear()
                observed.clear()
                payload = self.delta_apply_fixture(
                    diff=b"x" * 8, files=[("source.py", b"q")], plans=[("cache/plan.json", b"{}")])
                with self.assertRaisesRegex(ValueError, "expanded delta exceeds.*staged plan"):
                    port_delta.apply_delta(root, payload)
                self.assertEqual(observed, [11, 3, 2])
                self.assertEqual(applied, [(root, b"x" * 8)])
                self.assertEqual(source.read_bytes(), b"q")
                self.assertEqual(staged.read_bytes(), b"[]")

                # Zero remaining accepts empty real entries. Uninitialized
                # submodule deltas remain skipped without expanding them.
                applied.clear()
                observed.clear()
                payload = self.delta_apply_fixture(
                    diff=b"x" * 10, files=[("source.py", b"")], plans=[("cache/plan.json", b"")],
                    subdiffs=[("absent", b"x" * 20)],
                )
                result = port_delta.apply_delta(root, payload)
                self.assertEqual(result["submodule_diffs_applied"], 0)
                self.assertEqual(observed, [11, 1, 1])
                self.assertEqual(applied, [(root, b"x" * 10)])
                self.assertEqual(source.read_bytes(), b"")
                self.assertEqual(staged.read_bytes(), b"")

                wrong = self.delta_apply_fixture(files=[("source.py", b"z")])
                wrong["untracked"][0]["sha256"] = "0" * 64
                observed.clear()
                with self.assertRaisesRegex(ValueError, "untracked file SHA-256 mismatch"):
                    port_delta.apply_delta(root, wrong)
                self.assertEqual(observed, [5])
                self.assertEqual(source.read_bytes(), b"")

    def test_apply_delta_default_staged_boundary_is_enforced_before_write(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            cap = port_delta.DEFAULT_MAX_PLAN_BYTES
            raw = b"x" * cap
            staged = root / "cache" / "plan.json"
            head = subprocess.CompletedProcess([], 0, stdout=b"a" * 40, stderr=b"")
            original_read = gzip.GzipFile.read
            observed = []

            def bounded_read(stream, size):
                observed.append(size)
                return original_read(stream, size)

            with (mock.patch.object(port_delta, "_git", return_value=head) as git,
                  mock.patch.object(gzip.GzipFile, "read", autospec=True, side_effect=bounded_read)):
                port_delta.apply_delta(root, self.delta_apply_fixture(plans=[("cache/plan.json", raw)]))
                with self.assertRaisesRegex(ValueError, "expanded delta exceeds.*staged plan"):
                    port_delta.apply_delta(root, self.delta_apply_fixture(plans=[("cache/plan.json", raw + b"1")]))
                self.assertEqual(observed, [cap + 1, cap + 1])
                self.assertEqual([call.args[1:] for call in git.call_args_list],
                                 [("rev-parse", "--verify", "HEAD")] * 2)
            self.assertEqual(staged.read_bytes(), raw)

    def test_apply_delta_refuses_direct_hardlink_writes_and_retains_prior_entries(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root, outside = base / "checkout", base / "outside"
            root.mkdir()
            outside.mkdir()
            foreign = outside / "inert.py"
            other_plan = outside / "inert.json"
            foreign.write_bytes(b"other source")
            other_plan.write_bytes(b"other plan")
            alias = root / "source.py"
            cache = root / "cache"
            cache.mkdir()
            staged_alias = cache / "plan.json"
            try:
                os.link(foreign, alias)
                os.link(other_plan, staged_alias)
            except (OSError, NotImplementedError):
                self.skipTest("hardlinks are not supported in this fixture")
            head = subprocess.CompletedProcess([], 0, stdout=b"a" * 40, stderr=b"")
            original_read = gzip.GzipFile.read
            observed = []

            def bounded_read(stream, size):
                observed.append(size)
                return original_read(stream, size)

            # The first safe entry is written; the later stable alias is
            # refused before decoding, preserving existing partial order.
            with (mock.patch.object(port_delta, "_git", return_value=head),
                  mock.patch.object(gzip.GzipFile, "read", autospec=True, side_effect=bounded_read)):
                with self.assertRaisesRegex(ValueError, "multiply-linked delta destination"):
                    port_delta.apply_delta(root, self.delta_apply_fixture(
                        files=[("ordinary.py", b"first"), ("source.py", b"replacement")]))
                self.assertEqual(observed, [port_delta.DEFAULT_MAX_FILE_BYTES + 1])
                self.assertEqual((root / "ordinary.py").read_bytes(), b"first")
            untouched = self.delta_apply_fixture(plans=[("cache/plan.json", b"replacement")])
            with (mock.patch.object(port_delta, "_git", return_value=head),
                  mock.patch.object(port_delta.gzip, "GzipFile", side_effect=AssertionError("aliased decode"))):
                with self.assertRaisesRegex(ValueError, "multiply-linked staged plan destination"):
                    port_delta.apply_delta(root, untouched)
            self.assertEqual(foreign.read_bytes(), b"other source")
            self.assertEqual(alias.read_bytes(), b"other source")
            self.assertEqual(other_plan.read_bytes(), b"other plan")
            self.assertEqual(staged_alias.read_bytes(), b"other plan")

            valid = self.delta_apply_fixture(files=[("ordinary.py", b"updated"), ("new/file.py", b"new")])
            valid["untracked"][1]["executable"] = True
            with mock.patch.object(port_delta, "_git", return_value=head):
                self.assertEqual(port_delta.apply_delta(root, valid)["untracked_written"], 2)
            self.assertEqual((root / "ordinary.py").read_bytes(), b"updated")
            created = root / "new/file.py"
            self.assertEqual(created.read_bytes(), b"new")
            if os.name != "nt":
                self.assertTrue(created.stat().st_mode & 0o111)

    def test_apply_delta_refuses_stable_redirects_and_wrong_destination_shapes(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root, outside = base / "checkout", base / "outside"
            root.mkdir()
            outside.mkdir()
            foreign = outside / "file.py"
            foreign.write_bytes(b"untouched")
            cache = root / "cache"
            cache.mkdir()
            head = subprocess.CompletedProcess([], 0, stdout=b"a" * 40, stderr=b"")

            def link(path, target, *, directory=False):
                try:
                    path.symlink_to(target, target_is_directory=directory)
                except (OSError, NotImplementedError):
                    self.skipTest("symlinks are not supported in this fixture")

            def reject(payload, expected):
                with (mock.patch.object(port_delta, "_git", return_value=head),
                      mock.patch.object(port_delta.gzip, "GzipFile", side_effect=AssertionError("decode")),
                      mock.patch.object(Path, "mkdir", side_effect=AssertionError("mkdir")),
                      mock.patch.object(Path, "write_bytes", side_effect=AssertionError("write"))):
                    with self.assertRaisesRegex(ValueError, expected):
                        port_delta.apply_delta(root, payload)

            link(root / "linked-dir", outside, directory=True)
            link(cache / "linked.json", foreign)
            reject(self.delta_apply_fixture(files=[("linked-dir/file.py", b"x")]), "symlink or reparse")
            reject(self.delta_apply_fixture(plans=[("cache/linked.json", b"x")]), "symlink or reparse")
            self.assertEqual(foreign.read_bytes(), b"untouched")

            normal_dir = root / "normal"
            normal_dir.mkdir()
            ordinary = normal_dir / "file.py"
            ordinary.write_bytes(b"prior")
            plan = cache / "plan.json"
            plan.write_bytes(b"{}")
            original_lstat = Path.lstat
            for redirected, payload in (
                (normal_dir, self.delta_apply_fixture(files=[("normal/file.py", b"x")])),
                (ordinary, self.delta_apply_fixture(files=[("normal/file.py", b"x")])),
                (cache, self.delta_apply_fixture(plans=[("cache/plan.json", b"x")])),
                (plan, self.delta_apply_fixture(plans=[("cache/plan.json", b"x")])),
            ):
                def lstat(path):
                    if path != redirected and path.is_relative_to(redirected):
                        raise AssertionError("looked below redirected destination")
                    info = original_lstat(path)
                    if path == redirected:
                        return mock.Mock(st_mode=info.st_mode, st_file_attributes=0x400)
                    return info

                with (self.subTest(redirected=redirected),
                      mock.patch.object(port_delta.stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400, create=True),
                      mock.patch.object(Path, "lstat", autospec=True, side_effect=lstat)):
                    reject(payload, "symlink or reparse")
            self.assertEqual(ordinary.read_bytes(), b"prior")
            self.assertEqual(plan.read_bytes(), b"{}")

            bad_parent = root / "not-dir"
            bad_parent.write_bytes(b"file")
            reject(self.delta_apply_fixture(files=[("not-dir/file.py", b"x")]), "non-directory")
            self.assertEqual(bad_parent.read_bytes(), b"file")
            bad_leaf = cache / "directory.json"
            bad_leaf.mkdir()
            reject(self.delta_apply_fixture(plans=[("cache/directory.json", b"x")]), "nonregular")
            self.assertTrue(bad_leaf.is_dir())
            if hasattr(os, "mkfifo"):
                os.mkfifo(root / "never-open.py")
                reject(self.delta_apply_fixture(files=[("never-open.py", b"x")]), "nonregular")
                (root / "never-open.py").unlink()

    def test_hard_timeout_kills_hung_remote_job(self):
        with tempfile.TemporaryDirectory() as tmp:
            cwd = Path(tmp)
            t0 = time.monotonic()
            rc, _, _, timed_out = modal_worker.run_bounded_command(
                [sys.executable, "-c", "import time; time.sleep(30)"],
                cwd=cwd, env=dict(os.environ), timeout_s=0.4,
            )
            elapsed = time.monotonic() - t0
            self.assertEqual(rc, 124)
            self.assertTrue(timed_out)
            self.assertLess(elapsed, 5.0)

    def test_default_and_explicit_local_queue_never_initialize_remote_routing(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)
            qdir = base / "q"
            fake_config = base / "backends.json"
            fake_config.write_text(json.dumps({"modal": {"profiles": ["never"]}}), encoding="utf-8")
            env = {"MMC_HOST_ROLE": "colab", "MMC_BACKENDS_CONFIG": str(fake_config),
                   "MMC_MODAL_TOML": str(base / ".modal.toml")}
            deny = AssertionError("local queue must not inspect or initialize a remote backend")
            with (mock.patch.dict(os.environ, env),
                  mock.patch.object(modal_proxy, "load_backends_config", side_effect=deny),
                  mock.patch.object(modal_proxy, "default_backends_config", side_effect=deny),
                  mock.patch.object(modal_proxy, "discover_modal_profiles", side_effect=deny),
                  mock.patch.object(modal_proxy, "ModalAccountPool", side_effect=deny)):
                os.environ.pop("MMC_PORT_BACKEND", None)
                os.environ.pop("MMC_ALLOW_LOCAL_LAPTOP", None)
                for mode in (None, "local", "invalid-mode"):
                    if mode is not None:
                        os.environ["MMC_PORT_BACKEND"] = mode
                    router = port_backends.BackendRouter(
                        local_runner=lambda *a, **k: (0, {}), qdir=qdir,
                        config={"modal": {"profiles": ["never"]}, "ssh": {"enabled": True}},
                    )
                    self.assertEqual(router.mode, "local")
                    self.assertEqual(router.remote_capacity(), 0)
                    self.assertIsNone(router.modal)
                    self.assertIsNone(router.ssh)
                    for kind in ("light", "build", "native", "stock"):
                        self.assertFalse(router.has_remote_spillover(kind))
                        for hint in (None, "modal", "ssh"):
                            self.assertIs(router.choose(kind, local_slots_free=False, preferred_backend=hint),
                                          router.local)
                    self.assertEqual(router.summary()["modal"], {"enabled": False, "observed": False})

                # Actual queue admission and status use the same default constructor, not an
                # injected mock executor. The harmless local job must pass without a remote pool.
                os.environ.pop("MMC_PORT_BACKEND", None)
                submitted = port_queue.submit_job(
                    [sys.executable, "-c", "print('local-only')"],
                    root=repo, qdir=qdir, lane="create", kind="build", crates=["create"], autostart=False,
                )
                port_queue.run_worker(qdir, idle_exit=0, max_cycles=80, poll_interval=0.02)
                results = {j["job_id"]: j for j in port_queue.poll_results(qdir=qdir)["jobs"]}
                self.assertEqual(results[submitted["job_id"]]["status"], "passed")
                self.assertEqual(results[submitted["job_id"]]["result"]["backend"], "local")
                self.assertEqual(port_queue.queue_status(qdir)["backends"]["mode"], "local")
                self.assertFalse((qdir / "modal-proxy").exists())

                # The local-only mode is not permission to run heavy work on a laptop.
                os.environ["MMC_HOST_ROLE"] = "laptop"
                for mode in (None, "local"):
                    if mode is None:
                        os.environ.pop("MMC_PORT_BACKEND", None)
                    else:
                        os.environ["MMC_PORT_BACKEND"] = mode
                    router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=qdir)
                    self.assertIs(router.choose("light", preferred_backend="modal"), router.local)
                    for kind in ("build", "native", "stock"):
                        with self.assertRaisesRegex(port_backends.BackendUnavailableError, "laptop heavy compute is disabled"):
                            router.choose(kind, preferred_backend="modal")
                        self.assertFalse(router.has_remote_spillover(kind))

                laptop_q = base / "laptop-q"
                heavy = port_queue.submit_job(
                    [sys.executable, "-c", "raise AssertionError('must not launch')"],
                    root=repo, qdir=laptop_q, lane="create", kind="build", crates=["create"], autostart=False,
                )
                light = port_queue.submit_job(
                    [sys.executable, "-c", "print('laptop-light-only')"],
                    root=repo, qdir=laptop_q, lane="create", kind="light", autostart=False,
                )
                port_queue.run_worker(laptop_q, idle_exit=0, max_cycles=30, poll_interval=0.02)
                jobs = {j["job_id"]: j for j in port_queue.poll_results(qdir=laptop_q)["jobs"]}
                self.assertEqual(jobs[heavy["job_id"]]["status"], "queued")
                self.assertEqual(jobs[light["job_id"]]["status"], "passed")
                self.assertFalse((laptop_q / "modal-proxy").exists())

                # The existing explicit direct local opt-in remains available to authorized
                # callers/test environments, and never changes the remote routing restriction.
                os.environ["MMC_ALLOW_LOCAL_LAPTOP"] = "1"
                self.assertIs(router.choose("build"), router.local)
                self.assertFalse(router.has_remote_spillover("build"))

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_backend_router_laptop_disabled_default_and_colab_spillover(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["_config_present"] = True
            cfg["allow_local_laptop"] = False
            cfg["prefer_local_on_colab"] = True
            cfg["modal"]["profiles"] = ["acct1", "acct2"]

            router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=base / "q", config=cfg)

            # 1. On laptop: light -> local; heavy -> Modal (never laptop).
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=True):
                self.assertEqual(router.choose("light", local_slots_free=True).name, "local")
                self.assertEqual(router.choose("build", local_slots_free=True).name, "modal")
                self.assertEqual(router.choose("native", local_slots_free=True).name, "modal")
                self.assertEqual(router.choose("stock", local_slots_free=True).name, "modal")

                # If all Modal accounts are exhausted and laptop is disabled -> fails closed cleanly.
                router.modal.pool.release_account("acct1", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
                router.modal.pool.release_account("acct2", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
                with self.assertRaisesRegex(port_backends.BackendUnavailableError, "laptop heavy compute is disabled"):
                    router.choose("build", local_slots_free=True)

            # Reset accounts for Colab routing tests.
            router.modal.pool.reset_account("acct1")
            router.modal.pool.reset_account("acct2")

            # 2. On Colab: free local slots -> local first; when local slots full -> spill to Modal!
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=False):
                self.assertEqual(router.choose("light", local_slots_free=False).name, "local")
                self.assertEqual(router.choose("build", local_slots_free=True).name, "local")
                self.assertEqual(router.choose("build", local_slots_free=False).name, "modal")
                self.assertEqual(router.choose("stock", local_slots_free=False).name, "modal")

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_port_queue_end_to_end_routes_heavy_jobs_to_modal_and_light_locally(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)
            qdir = base / "q"
            cfg_path = base / "backends.json"
            cfg_path.write_text(json.dumps({
                "allow_local_laptop": False,
                "prefer_local_on_colab": False,
                "modal": {
                    "profiles": ["acct1", "acct2"],
                    "max_concurrency_per_account": 4,
                    "soft_spend_cap_usd_per_account": 30.0,
                    "repo_url": str(repo),
                },
            }), encoding="utf-8")

            dispatched_profiles = []

            def fake_invoke(self_pool, profile, payload, timeout_s):
                dispatched_profiles.append(profile)
                return modal_worker.execute_remote_job(
                    payload,
                    repo_mirror_dir=base / "mirror" / profile,
                    cargo_cache_dir=base / "cargo" / profile,
                    stock_assets_dir=base / "stock" / profile,
                )

            with (mock.patch.dict(os.environ, {"MMC_BACKENDS_CONFIG": str(cfg_path), "MMC_HOST_ROLE": "laptop"}),
                  mock.patch.object(modal_proxy.ModalAccountPool, "_default_invoke", new=fake_invoke)):
                sub_light = port_queue.submit_job(
                    [sys.executable, "-c", "print('local-light')"],
                    root=repo, qdir=qdir, lane="create", kind="light", autostart=False,
                )
                sub_heavy = port_queue.submit_job(
                    [sys.executable, "-c", "import json; print(json.dumps({'ran': 'remote'}))"],
                    root=repo, qdir=qdir, lane="create", kind="build", crates=["create"], autostart=False,
                )
                port_queue.run_worker(qdir, idle_exit=0, max_cycles=80, poll_interval=0.02)
                jobs = {j["job_id"]: j for j in port_queue.poll_results(qdir=qdir)["jobs"]}

            self.assertEqual(jobs[sub_light["job_id"]]["status"], "passed")
            self.assertEqual(jobs[sub_light["job_id"]]["result"]["backend"], "local")
            self.assertEqual(jobs[sub_heavy["job_id"]]["status"], "passed")
            self.assertEqual(jobs[sub_heavy["job_id"]]["result"]["backend"], "modal")
            self.assertEqual(jobs[sub_heavy["job_id"]]["result"]["parsed_json"], {"ran": "remote"})
            self.assertEqual(len(dispatched_profiles), 1)

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_zero_waste_routing_warm_cache_binpack_and_stale_lease_reap(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["_config_present"] = True
            cfg["modal"]["profiles"] = ["acct1", "acct2", "acct3"]
            cfg["modal"]["max_concurrency_per_account"] = 4
            cfg["modal"]["max_build_concurrency_per_account"] = 1

            # 1. On Colab steady-state: native stays free locally (never burns Modal on 1-2s warm checks).
            router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=base / "q1", config=cfg)
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=False):
                self.assertEqual(router.choose("native", local_slots_free=False).name, "local")
                self.assertEqual(router.choose("stock", local_slots_free=True).name, "local")
                self.assertEqual(router.choose("stock", local_slots_free=False).name, "modal")
                self.assertEqual(router.choose("build", local_slots_free=False).name, "modal")

            # 2. Expiring-credit burst mode (`modal_heavy_burst`): stock & build go directly to Modal
            #    while light & warm-native stay free on Colab, and auto-fallback to Colab when Modal caps out.
            burst_cfg = json.loads(json.dumps(cfg))
            burst_cfg["routing_policy"] = "modal_heavy_burst"
            burst_router = port_backends.BackendRouter(
                local_runner=lambda *a, **k: (0, {}), qdir=base / "q2", config=burst_cfg,
            )
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=False):
                self.assertEqual(burst_router.choose("light", local_slots_free=True).name, "local")
                self.assertEqual(burst_router.choose("native", local_slots_free=True).name, "local")
                self.assertEqual(burst_router.choose("build", local_slots_free=True).name, "modal")
                self.assertEqual(burst_router.choose("stock", local_slots_free=True).name, "modal")

            # 3. Warm-cache bin-packing for builds (drains acct1 first, max 1 concurrent build per account)
            #    vs parallel burst spread for stock.
            pool = burst_router.modal.pool
            b1 = pool.acquire_account(kind="build", crates=["create"])
            self.assertEqual(b1, "acct1")
            pool.release_account(b1, kind="build", ok=True, elapsed_s=30.0, crates=["create"])
            # Next build for a *different* crate STILL reuses acct1 (warm Cargo target volume) instead of cold-building on acct2!
            b2 = pool.acquire_account(kind="build", crates=["create-new-age"])
            self.assertEqual(b2, "acct1")
            # Concurrent build while acct1 is busy spills cleanly to acct2 (never conflicts on acct1's Cargo target!).
            b3 = pool.acquire_account(kind="build", crates=["create-new-age"])
            self.assertEqual(b3, "acct2")
            pool.release_account(b2, kind="build", ok=True, elapsed_s=15.0)
            pool.release_account(b3, kind="build", ok=True, elapsed_s=15.0)

            # Stock burst spreads across all 3 accounts in parallel.
            s_profiles = [pool.acquire_account(kind="stock") for _ in range(3)]
            self.assertEqual(s_profiles, ["acct1", "acct2", "acct3"])
            for p in s_profiles:
                pool.release_account(p, kind="stock", ok=True, elapsed_s=60.0)

            # 4. Dead-PID / expired lease is automatically reaped so a killed worker never wedges slots.
            with closing(modal_proxy.connect_proxy_db(pool.state_dir)) as conn:
                conn.execute(
                    "INSERT INTO modal_inflight_leases VALUES ('dead-lease', 'acct1', 'build', 99999999, 1.0, 2.0)"
                )
                conn.execute("UPDATE modal_accounts SET in_flight = 1 WHERE profile = 'acct1'")
            st = pool.status()
            acct1 = next(a for a in st["accounts"] if a["profile"] == "acct1")
            self.assertEqual(acct1["in_flight"], 0)
            self.assertEqual(acct1["build_in_flight"], 0)
            self.assertEqual(acct1["health"], "healthy")

            # 5. Read-only cache mode for concurrent stock containers isolates target dir and never writes to repo mirror.
            repo = _make_git_repo(base)
            mirror_dir = base / "ro-mirror"
            modal_worker.ensure_repo_mirror(mirror_dir, str(repo), subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=str(repo), text=True,
            ).strip())
            delta = port_delta.pack_delta(repo)
            resp = modal_worker.execute_remote_job(
                {
                    "cmd": [sys.executable, "-c", "import json, os; print(json.dumps({'td': os.environ['CARGO_TARGET_DIR']}))"],
                    "rel_cwd": ".", "kind": "stock", "crates": [], "env": {},
                    "timeout_s": 20, "repo_url": str(repo), "delta": delta,
                },
                repo_mirror_dir=mirror_dir,
                cargo_cache_dir=base / "ro-cargo",
                stock_assets_dir=base / "ro-stock",
                read_only_caches=True,
            )
            self.assertEqual(resp["exit_code"], 0, resp)
            self.assertNotIn(str(base / "ro-cargo"), resp["parsed_json"]["td"])

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_remote_env_isolation_cohort_staging_toml_normalize_and_dropped_receipts(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            # 1. Colab single-line pasted TOML normalizes into valid TOML.
            single_line = '[acct1] token_id = "ak-123456789" token_secret = "as-123456789" [acct2] token_id = "ak-abcdefghi" token_secret = "as-abcdefghi" active = true'
            norm = modal_proxy.normalize_modal_toml(single_line)
            self.assertIn("\n[acct2]\n", norm)
            self.assertIn("token_id =", norm)

            # 2. build_remote_env never lets caller PATH / HOME / JAVA_HOME / host paths overwrite container env.
            env = modal_worker.build_remote_env(
                {
                    "PATH": "/content/bad/bin",
                    "HOME": "/content/badhome",
                    "JAVA_HOME": r"C:\Program Files\Java\jdk-25",
                    "MMC_STOCK_GRADLE_HOME": "/content/mmc-public-pilot/inputs/stock-gradle-home",
                    "RUSTFLAGS": "-C target-cpu=native",
                    "MMC_PORT_CARGO_PROFILE": "dev-pack",
                },
                cargo_cache_dir=base / "cargo",
                stock_assets_dir=base / "stock",
            )
            self.assertNotEqual(env.get("PATH"), "/content/bad/bin")
            self.assertNotEqual(env.get("HOME"), "/content/badhome")
            self.assertNotEqual(env.get("JAVA_HOME"), r"C:\Program Files\Java\jdk-25")
            self.assertNotIn("MMC_STOCK_GRADLE_HOME", env)
            self.assertIn("-C target-cpu=native", env["RUSTFLAGS"])
            self.assertEqual(env["MMC_PORT_CARGO_PROFILE"], "dev-pack")

            # 3. Reviewed cohort plan + manifest under cache/ are staged into remote worktree & sub-cwd rebases cleanly.
            repo = _make_git_repo(base)
            (repo / "cache" / "demo").mkdir(parents=True)
            native_path = repo / "cache" / "demo" / "native.json"
            native_path.write_text(json.dumps({"cases": []}), encoding="utf-8")
            cohort_path = repo / "cache" / "demo" / "cohort.json"
            cohort_path.write_text(
                json.dumps({"version": 1, "tasks": [{"id": "n1", "kind": "native", "manifest": {"path": str(native_path)}}]}),
                encoding="utf-8",
            )
            (repo / "sub").mkdir()
            (repo / "sub" / "probe.py").write_text(
                "import json, pathlib, sys; "
                "assert pathlib.Path('../cache/demo/cohort.json').is_file(); "
                "assert pathlib.Path('../cache/demo/native.json').is_file(); "
                "print(json.dumps({'ok': True, 'argv': sys.argv[1:]}))\n",
                encoding="utf-8",
            )
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["modal"]["profiles"] = ["acct1"]
            cfg["modal"]["repo_url"] = str(repo)

            def local_exec(profile, payload, timeout_s):
                return modal_worker.execute_remote_job(
                    payload,
                    repo_mirror_dir=base / "mirror",
                    cargo_cache_dir=base / "cargo2",
                    stock_assets_dir=base / "stock2",
                )

            pool = modal_proxy.ModalAccountPool(config=cfg, state_dir=base / "state", invoker=local_exec)
            rc, res = pool.dispatch_job(
                cmd=[sys.executable, str(repo / "sub" / "probe.py"), "--run-cohort", str(cohort_path)],
                checkout_root=repo,
                cwd=repo / "sub",
                kind="build",
                plan_path=str(cohort_path),
            )
            self.assertEqual(rc, 0, res)
            self.assertEqual(res["parsed_json"]["ok"], True)
            self.assertEqual(res["parsed_json"]["argv"][1], "../cache/demo/cohort.json")

            # 4. Dropped receipts due to aggregate byte budget are counted.
            rcpt_dir = repo / "run" / "importer-cohorts" / ("b" * 64)
            rcpt_dir.mkdir(parents=True)
            (rcpt_dir / "result.json").write_text("{" + (" " * 200) + "}", encoding="utf-8")
            (rcpt_dir / "state.json").write_text("{" + (" " * 200) + "}", encoding="utf-8")
            kept, dropped = port_delta.collect_receipts_with_stats(repo, max_total_bytes=250)
            self.assertEqual(len(kept), 1)
            self.assertEqual(dropped, 1)

            # 5. Laptop stays off heavy compute when Modal is configured even if temporarily at capacity.
            laptop_cfg = modal_proxy.default_backends_config(base / "none.toml")
            laptop_cfg["_config_present"] = False
            laptop_cfg["allow_local_laptop"] = False
            laptop_cfg["modal"]["profiles"] = ["acct1"]
            laptop_cfg["modal"]["max_build_concurrency_per_account"] = 1
            router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=base / "lq", config=laptop_cfg)
            router.modal.pool.reserve_lease(kind="build")
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=True):
                with self.assertRaisesRegex(port_backends.BackendUnavailableError, "laptop heavy compute is disabled"):
                    router.choose("build", local_slots_free=True)


    def test_prebuilt_delta_uses_real_producer_schema(self):
        # Mirror pack_delta's exact v1 keys and bounded synthetic payloads;
        # no Git checkout, provider or real command is needed.
        def encoded(data):
            return base64.b64encode(gzip.compress(data, compresslevel=6)).decode("ascii")

        def diff_row(data):
            return {
                "diff_sha256": hashlib.sha256(data).hexdigest(),
                "diff_bytes": len(data),
                "diff_gz_b64": encoded(data) if data else "",
            }

        def entry(path, data):
            return {
                "path": path,
                "sha256": hashlib.sha256(data).hexdigest(),
                "data_b64": encoded(data),
            }

        def payload(*, diff=b"", files=(), plans=(), subdiff=b""):
            result = {
                "schema": 1,
                "base_commit": "a" * 40,
                "input_sig": "b" * 24,
                **diff_row(diff),
                "untracked": [
                    {**entry(path, data), "executable": False} for path, data in files
                ],
                "staged_plans": [entry(path, data) for path, data in plans],
                "skipped_untracked_count": 0,
                "submodules": {"engine/pumpkin": "c" * 40},
                "submodule_diffs": {"engine/pumpkin": diff_row(subdiff)} if subdiff else {},
                "uncompressed_bytes": len(diff) + len(subdiff)
                    + sum(len(data) for _, data in (*files, *plans)),
            }
            result["wire_bytes"] = len(json.dumps(result, separators=(",", ":")).encode("utf-8"))
            return result

        clean = payload()
        self.assertFalse(modal_worker.delta_touches_rust_sources(clean))
        self.assertFalse(modal_worker.delta_touches_rust_sources(
            payload(plans=[("cache/reviewed.json", b"{}")]),
        ))
        self.assertFalse(modal_worker.delta_touches_rust_sources(
            {**clean, "skipped_untracked_count": 1},
        ))

        tracked_diff = (
            b"diff --git a/src/lib.rs b/src/lib.rs\n"
            b"--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-// old\n+// new\n"
        )
        self.assertFalse(modal_worker.delta_touches_rust_sources(
            {**clean, "submodules": {}},
        ))
        for label, dirty in (
            ("tracked", payload(diff=tracked_diff)),
            ("untracked", payload(files=[("src/new.rs", b"// inert")])),
            ("engine", payload(subdiff=tracked_diff)),
            ("unknown-patch", payload(diff=tracked_diff.replace(b"src/lib.rs", b"docs/notes.txt"))),
            ("absent", None),
            ("legacy-fields", {"files": {"tests/example.txt": "x"}}),
            ("wrong-schema", {**clean, "schema": 2}),
            ("unknown-field", {**clean, "new_source_delta": []}),
            ("missing-diff", {k: v for k, v in clean.items() if k != "diff_bytes"}),
            ("missing-untracked", {k: v for k, v in clean.items() if k != "untracked"}),
            ("missing-submodule-diffs", {k: v for k, v in clean.items() if k != "submodule_diffs"}),
            ("inconsistent-compressed", {**clean, "diff_gz_b64": encoded(b"inert")}),
            ("inconsistent-hash", {**clean, "diff_sha256": "d" * 64}),
            ("malformed-count", {**clean, "diff_bytes": False}),
            ("unknown-untracked", {**clean, "untracked": None}),
            ("unknown-submodule-diffs", {**clean, "submodule_diffs": None}),
        ):
            with self.subTest(label=label):
                self.assertTrue(modal_worker.delta_touches_rust_sources(dirty))

    def test_parallel_native_routing_warm_scaledown_and_prebuilt_binary_staging(self):
        self.assertEqual(modal_proxy.select_modal_function_name("stock"), "run_stock_job")
        self.assertEqual(modal_proxy.select_modal_function_name("native"), "run_native_job")
        self.assertEqual(modal_proxy.select_modal_function_name("build"), "run_build_or_native")
        self.assertEqual(modal_proxy.select_modal_function_name(None), "run_build_or_native")

        runner_src = modal_proxy.build_modal_invoke_runner("moddedmc-worker", "run_native_job")
        compile(runner_src, "<modal-runner>", "exec")
        self.assertIn("fn.hydrate()", runner_src)
        self.assertIn("modal.exception.NotFoundError", runner_src)
        self.assertGreater(runner_src.index("res = fn.remote(payload)"), runner_src.index("run_build_or_native"))

        self.assertEqual(modal_worker.DEFAULT_NATIVE_MAX_CONTAINERS, 4)
        self.assertGreaterEqual(modal_worker.DEFAULT_BUILD_SCALEDOWN_S, 10)

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cargo_cache = root / "cargo-cache"
            pack_dir = cargo_cache / "target" / "pack"
            pack_dir.mkdir(parents=True)
            for name in ("pack-dev", "moddedmc-bot", "moddedmc-harness"):
                (pack_dir / name).write_bytes(b"ELF-prebuilt-" + name.encode("ascii"))
            (pack_dir / "unrelated-file").write_bytes(b"ignore")

            # Unverified cache (no manifest) refuses staging by filename alone.
            eph_unverified = root / "eph-unverified"
            modal_worker.build_remote_env(
                {}, cargo_cache_dir=cargo_cache, stock_assets_dir=root / "stock",
                cpus=4, ephemeral_target_dir=eph_unverified, expected_base_commit="abc123",
            )
            self.assertFalse((eph_unverified / "pack" / "pack-dev").exists())

            # Write verified manifest; wrong commit or dirty Rust delta still refuses staging.
            modal_worker.write_prebuilt_manifest(cargo_cache, base_commit="abc123", submodules={"engine/pumpkin": "eng999"})
            for sub_name, commit, dirty in (("wrong-commit", "def456", False), ("dirty", "abc123", True)):
                eph = root / f"eph-{sub_name}"
                modal_worker.build_remote_env(
                    {}, cargo_cache_dir=cargo_cache, stock_assets_dir=root / "stock",
                    cpus=4, ephemeral_target_dir=eph, expected_base_commit=commit,
                    expected_submodules={"engine/pumpkin": "eng999"}, delta_invalidates_rust=dirty,
                )
                self.assertFalse((eph / "pack" / "pack-dev").exists())

            # Matching commit + clean delta stages verified binaries only.
            eph_ok = root / "eph-ok"
            env = modal_worker.build_remote_env(
                {}, cargo_cache_dir=cargo_cache, stock_assets_dir=root / "stock",
                cpus=4, ephemeral_target_dir=eph_ok, expected_base_commit="abc123",
                expected_submodules={"engine/pumpkin": "eng999"},
            )
            self.assertEqual(env["CARGO_TARGET_DIR"], str(eph_ok))
            for name in ("pack-dev", "moddedmc-bot", "moddedmc-harness"):
                self.assertEqual((eph_ok / "pack" / name).read_bytes(), b"ELF-prebuilt-" + name.encode("ascii"))
            self.assertFalse((eph_ok / "pack" / "unrelated-file").exists())

            # Tampered binary fails sha256 check and is skipped.
            (pack_dir / "pack-dev").write_bytes(b"TAMPERED")
            eph_tampered = root / "eph-tampered"
            modal_worker.build_remote_env(
                {}, cargo_cache_dir=cargo_cache, stock_assets_dir=root / "stock",
                cpus=4, ephemeral_target_dir=eph_tampered, expected_base_commit="abc123",
                expected_submodules={"engine/pumpkin": "eng999"},
            )
            self.assertFalse((eph_tampered / "pack" / "pack-dev").exists())
            self.assertTrue((eph_tampered / "pack" / "moddedmc-bot").exists())

class ScopedPhaseProgressTests(unittest.IsolatedAsyncioTestCase):
    class Stream:
        def __init__(self, chunks, *, hang=False, fail=False, close_fail=False):
            self.chunks = chunks
            self.hang = hang
            self.fail = fail
            self.close_fail = close_fail
            self.closed = False
            self.iterated = False

        async def __aiter__(self):
            import asyncio

            self.iterated = True
            for chunk in self.chunks:
                yield chunk
            if self.fail:
                raise RuntimeError("unrelated-private-output")
            if self.hang:
                await asyncio.Event().wait()

        async def aclose(self):
            self.closed = True
            if self.close_fail:
                raise RuntimeError("unrelated-private-close-error")

    def setUp(self):
        self.authority = {
            "job": "mmc-backlog-demo", "sandbox": "sb-01DEMO", "process": "ex-01demo",
            "intent_sha256": "a" * 64, "phases": ("source", "strict", "pack"),
        }

    @staticmethod
    def frame(**row):
        return "MMC_SCOPED_PHASE_V1 " + json.dumps(row) + "\n"

    def start(self, name):
        return self.frame(event="start", name=name)

    def complete(self, name, **updates):
        row = dict(
            event="completed", name=name, rc=0, seconds=1.25,
            stdout={"bytes": 11, "sha256": "b" * 64},
            stderr={"bytes": 0, "sha256": hashlib.sha256(b"").hexdigest()},
        )
        row.update(updates)
        return self.frame(**row)

    async def read(self, stream, timeout=1):
        return await port_delta.read_scoped_phase_progress(
            stream, **self.authority, timeout_seconds=timeout,
        )

    async def test_split_whole_frames_only_retain_metadata_and_ordered_observed_subset(self):
        # The actual SDK can split anywhere, including the prefix and JSON.
        # Old stage JSON or other output may contain commands; never return it.
        sequence = (
            '{"name":"source","argv":["unrelated-private-output"]}\n'
            + ("not-a-frame" * 500) + "\n"
            + self.start("source") + self.complete("source")
            + self.start("pack") + self.complete("pack")[:-1]
        )
        stream = self.Stream([sequence[i:i + 29] for i in range(0, len(sequence), 29)])
        report = await self.read(stream)
        self.assertEqual(report["observation"], "eof")
        self.assertTrue(stream.closed and report["reader_closed"])
        expected = [
            "phase-progress-001-start.json", "phase-progress-001-completed.json",
            "phase-progress-003-start.json",
        ]
        self.assertEqual([name for name, _ in report["receipts"]], expected)
        started, complete, active = [row for _, row in report["receipts"]]
        self.assertEqual(started["phase"], "source")
        self.assertEqual(complete["rc"], 0)
        self.assertEqual(complete["seconds"], 1.25)
        self.assertEqual(complete["stdout"], {"bytes": 11, "sha256": "b" * 64})
        self.assertEqual(complete["stderr"], {"bytes": 0, "sha256": hashlib.sha256(b"").hexdigest()})
        self.assertEqual(active["phase"], "pack")
        self.assertNotIn("rc", active)
        for row in (started, complete, active, report):
            self.assertTrue(row["diagnostic_only"])
            self.assertFalse(row["raw_logs_durably_verified"])
            self.assertFalse(row["terminal_verified"])
            self.assertFalse(row["qualification"])
        for row in (started, complete, active):
            for key in ("job", "sandbox", "process", "intent_sha256"):
                self.assertEqual(row[key], self.authority[key])
        self.assertNotIn("unrelated-private-output", repr(report))
        self.assertNotIn("not-a-frame", repr(report))

    async def test_timeout_keeps_observed_completed_and_started_receipts(self):
        stream = self.Stream([self.start("source"), self.complete("source"),
                              self.start("strict"), self.complete("strict")[:42]], hang=True)
        report = await self.read(stream, timeout=0.02)
        self.assertEqual(report["observation"], "read-timeout")
        self.assertTrue(stream.closed and report["reader_closed"])
        self.assertEqual([name for name, _ in report["receipts"]], [
            "phase-progress-001-start.json", "phase-progress-001-completed.json",
            "phase-progress-002-start.json",
        ])
        self.assertFalse(report["terminal_verified"])

    async def test_malformed_duplicate_or_unreviewed_frames_fail_closed(self):
        prefix = self.start("source") + self.complete("source")
        for bad in (
            self.start("source"), self.complete("strict"), self.start("unknown"),
            self.start("../escape"), self.frame(event="start", name="strict", argv=["secret"]),
            'MMC_SCOPED_PHASE_V1 {"event":"start","name":"strict","name":"pack"}\n',
            self.start("strict") + self.start("pack"),
            self.start("strict") + self.complete("strict", rc=True),
            self.start("strict") + self.complete("strict", seconds=float("nan")),
            self.start("strict") + self.complete("strict", stderr={"bytes": 0, "sha256": "c" * 64}),
            self.start("strict") + self.complete("strict", stdout={"bytes": -1, "sha256": "c" * 64}),
            self.start("strict") + self.complete("strict", stdout={"bytes": 1, "sha256": "D" * 64}),
            "MMC_SCOPED_PHASE_V1 " + "x" * 1024 + "\n",
        ):
            with self.subTest(bad=bad[:50]):
                stream = self.Stream([prefix, bad])
                report = await self.read(stream)
                self.assertEqual(report["observation"], "invalid-frame")
                self.assertTrue(report["reader_closed"])
                observed = [name for name, _ in report["receipts"]]
                self.assertEqual(observed[:2], [
                    "phase-progress-001-start.json", "phase-progress-001-completed.json",
                ])
                self.assertNotIn("phase-progress-002-completed.json", observed)
                self.assertNotIn("phase-progress-003-completed.json", observed)
                self.assertNotIn("secret", repr(report))

    async def test_total_byte_limit_and_errors_preserve_only_observed_metadata(self):
        initial = self.start("source") + self.complete("source")
        stream = self.Stream([initial, "x" * (256 << 10)])
        report = await self.read(stream)
        self.assertEqual(report["observation"], "byte-limit")
        self.assertEqual(len(report["receipts"]), 2)
        self.assertTrue(report["reader_closed"])
        stream = self.Stream([initial, *[""] * 4096])
        report = await self.read(stream)
        self.assertEqual(report["observation"], "chunk-limit")
        self.assertEqual(len(report["receipts"]), 2)
        self.assertTrue(report["reader_closed"])
        stream = self.Stream([initial], fail=True, close_fail=True)
        report = await self.read(stream)
        self.assertEqual(report["observation"], "stream-error")
        self.assertEqual(len(report["receipts"]), 2)
        self.assertTrue(stream.closed)
        self.assertFalse(report["reader_closed"])
        self.assertNotIn("unrelated-private-", repr(report))

    async def test_invalid_authority_never_reads_stream(self):
        for key, value in (
            ("job", "../out"), ("sandbox", "other"), ("process", "other"),
            ("intent_sha256", "A" * 64), ("phases", ("source", "source")),
            ("phases", ("source", "bad/phase")), ("phases", ()),
        ):
            stream = self.Stream([])
            with self.subTest(key=key, value=value):
                with self.assertRaisesRegex(ValueError, "invalid scoped phase authority"):
                    await port_delta.read_scoped_phase_progress(
                        stream, **(self.authority | {key: value}), timeout_seconds=1,
                    )
                self.assertFalse(stream.iterated)
        stream = self.Stream([])
        with self.assertRaisesRegex(ValueError, "invalid scoped phase status timeout"):
            await self.read(stream, timeout=4)
        self.assertFalse(stream.iterated)


if __name__ == "__main__":
    unittest.main()
