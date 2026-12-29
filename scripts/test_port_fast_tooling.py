import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import pack_mod
import run_port_tests


class PackModTests(unittest.TestCase):
    def test_pack_crate_no_build_writes_valid_mmc(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "src" / "abi.rs").write_text("pub const ABI_VERSION: u32 = 42;\n", encoding="utf-8")
            (root / "scripts").mkdir(parents=True)
            (root / "scripts" / "mod-dependencies.json").write_text('{"demo": ["curios"]}\n', encoding="utf-8")

            crate_dir = root / "mods" / "demo"
            (crate_dir / "resources" / "data" / "demo").mkdir(parents=True)
            (crate_dir / "resources" / "assets" / "demo").mkdir(parents=True)
            (crate_dir / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "1.2.3"\n', encoding="utf-8")
            (crate_dir / "LICENSE.md").write_text("MIT\n", encoding="utf-8")
            (crate_dir / "resources" / "data" / "demo" / "recipe.json").write_text("{}\n", encoding="utf-8")
            (crate_dir / "resources" / "assets" / "demo" / "lang.json").write_text("{}\n", encoding="utf-8")

            _, entry_lib_name, pattern = pack_mod.host_lib_spec()
            lib_dir = root / "target" / "pack"
            lib_dir.mkdir(parents=True)
            lib_file = lib_dir / pattern.format(stem="demo")
            lib_file.write_bytes(b"ELF-FAKE-BYTES")

            out_dir = root / "out"
            with mock.patch.dict(os.environ, {}, clear=False):
                os.environ.pop("CARGO_TARGET_DIR", None)
                out = pack_mod.pack_crate(
                    crate="demo",
                    root=root,
                    out_dir=out_dir,
                    profile="pack",
                    no_build=True,
                )

            self.assertEqual(out, out_dir / "demo.mmc")
            with zipfile.ZipFile(out, "r") as zf:
                names = set(zf.namelist())
                self.assertEqual(
                    names,
                    {"mod.json", entry_lib_name, "data/demo/recipe.json", "assets/demo/lang.json", "LICENSE.md"},
                )
                meta = json.loads(zf.read("mod.json").decode("utf-8"))
                self.assertEqual(meta, {"id": "demo", "version": "1.2.3", "abi": 42, "dependencies": ["curios"]})
                self.assertEqual(zf.read(entry_lib_name), b"ELF-FAKE-BYTES")
                self.assertEqual(zf.getinfo(entry_lib_name).compress_type, zipfile.ZIP_STORED)

    def test_unproved_mmc_cache_never_bypasses_cargo_or_sdk_guard(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "src" / "abi.rs").write_text("pub const ABI_VERSION: u32 = 42;\n")
            (root / "Cargo.toml").write_text("[workspace]\n")
            target, cache = root / "target", root / "old-cache"
            (target / "pack").mkdir(parents=True)
            cache.mkdir()
            _, entry, pattern = pack_mod.host_lib_spec()
            # Representative current local dependencies shared by three pack owners.
            shared = {"block-components": b"old-block", "recipe-conditions": b"old-recipe",
                      "sophisticated-template-data": b"old-template"}
            inputs = {"create": ["block-components", "recipe-conditions"],
                      "refinedstorage": ["block-components"],
                      "sophisticated-backpacks": ["recipe-conditions", "sophisticated-template-data"]}
            names = list(inputs)
            for dependency, content in shared.items():
                directory = root / "shared" / dependency
                directory.mkdir(parents=True)
                (directory / "Cargo.toml").write_text(f'[package]\nname="{dependency}"\nversion="1.0.0"\n')
                (directory / "lib.rs").write_bytes(content)
            for name, dependencies in inputs.items():
                crate = root / "mods" / name
                crate.mkdir(parents=True)
                manifest = f'[package]\nname="{name}"\nversion="1.0.0"\n[dependencies]\n'
                manifest += "".join(f'{dep}={{path="../../shared/{dep}"}}\n' for dep in dependencies)
                (crate / "Cargo.toml").write_text(manifest)

            def old_key(name):
                return pack_mod.compute_mod_artifact_key(crate=name, root=root, profile="pack",
                                                         dependencies=[], features=["test"], deflate=None)

            def outputs_for(name):
                return name.encode() + b":" + b";".join(
                    (root / "shared" / dep / "lib.rs").read_bytes() for dep in inputs[name])

            with (mock.patch.dict(os.environ, {"MMC_MOD_CACHE_DIR": str(cache),
                                               "CARGO_TARGET_DIR": str(target)}, clear=True),
                  mock.patch.object(pack_mod, "_rustc_version_key", return_value="rustc fixture")):
                keys = {name: old_key(name) for name in names}
                for name, key in keys.items():
                    # These are genuine old-format candidates the former restore
                    # accepted: mod.json exists, but the native library is stale.
                    with zipfile.ZipFile(cache / f"{name}-{key}.mmc", "w") as archive:
                        archive.writestr("mod.json", json.dumps({"id": name, "version": "1.0.0", "abi": 42}))
                        archive.writestr(entry, outputs_for(name))
                before = {p.name: p.read_bytes() for p in cache.iterdir()}
                for dependency in shared:
                    (root / "shared" / dependency / "lib.rs").write_bytes(b"changed-" + dependency.encode())
                self.assertEqual({name: old_key(name) for name in names}, keys)

                def build(command, **kwargs):
                    # The ordinary Cargo invocation is the only operation allowed
                    # to determine the selected libraries. Model its changed outputs.
                    for index, arg in enumerate(command[:-1]):
                        if arg == "-p":
                            name = command[index + 1]
                            (target / "pack" / pattern.format(stem=name.replace("-", "_"))).write_bytes(outputs_for(name))
                    return mock.Mock(returncode=0)

                with (mock.patch.object(pack_mod, "_try_restore_cached_mmc") as restore,
                      mock.patch.object(pack_mod, "_store_cached_mmc") as store,
                      mock.patch.object(pack_mod, "guard_shared_sdk_cache", return_value=None) as guard,
                      mock.patch.object(pack_mod.subprocess, "run", side_effect=build) as cargo):
                    outputs = pack_mod.pack_crates(crates=names, root=root, features=["test"], artifact_cache=cache)
                    self.assertEqual(cargo.call_args.args[0], ["cargo", "build", "--profile", "pack",
                                                               "-p", names[0], "-p", names[1], "-p", names[2],
                                                               "--features", "test"])
                    pack_mod.pack_crate(crate=names[0], root=root, features=["test"])
                    self.assertEqual(cargo.call_args.args[0], ["cargo", "build", "--profile", "pack",
                                                               "-p", names[0], "--features", "test"])
                    self.assertEqual(cargo.call_count, 2)
                    self.assertEqual(guard.call_count, 2)
                    restore.assert_not_called()
                    store.assert_not_called()
                self.assertEqual({p.name: p.read_bytes() for p in cache.iterdir()}, before)
                for name, path in zip(names, outputs):
                    with zipfile.ZipFile(path) as archive:
                        self.assertEqual(archive.read(entry), outputs_for(name))
                    with zipfile.ZipFile(cache / f"{name}-{keys[name]}.mmc") as old:
                        self.assertNotEqual(old.read(entry), outputs_for(name))

    def test_pack_crate_rejects_self_dependency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaises(ValueError):
                pack_mod.resolve_dependencies("demo", ["demo"], root)

    def test_tracked_test_fixture_include_preflight(self):
        self._with_isolated_git_fixture(self._exercise_tracked_test_fixture_include_preflight)

    def test_tracked_generated_module_lock_preflight(self):
        self._with_isolated_git_fixture(self._exercise_tracked_generated_module_lock_preflight)

    def test_fixture_preflight_reads_tracked_locks_from_the_actual_checkout(self):
        self._with_isolated_git_fixture(self._exercise_fixture_preflight_git_context)

    def _exercise_fixture_preflight_git_context(self, root):
        import subprocess
        from port_modules import LOCK

        def git(repo, *args):
            return subprocess.run(["git", "--no-replace-objects", "--literal-pathspecs", *args], cwd=repo,
                                  check=True, capture_output=True).stdout

        def prepare(repo, message):
            git(repo, "init")
            git(repo, "config", "user.name", "Fixture Test")
            git(repo, "config", "user.email", "fixture@example.invalid")
            git(repo, "config", "core.autocrlf", "false")
            for name, data in (("Cargo.toml", b'[package]\nname="demo"\n'),
                               ("src/lib.rs", b"// owned fixture source\n")):
                path = repo / "mods/demo" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
            git(repo, "add", ".")
            git(repo, "commit", "-m", message)
            return git(repo, "rev-parse", "HEAD").decode("ascii").strip()

        original = prepare(root, "actual selected fixture")
        # The actual checkout now has an invalid *tracked* lock, unlike the
        # independent shadow checkout with the same selected Rust and manifest.
        lock = root / "mods/demo" / LOCK
        lock.write_bytes(b"{}")
        git(root, "add", str(lock.relative_to(root)))
        git(root, "commit", "-m", "actual tracked invalid lock")
        shadow = root.parent / "shadow"
        shadow.mkdir()
        shadow_head = prepare(shadow, "different selected shadow fixture")
        self.assertNotEqual(shadow_head, git(root, "rev-parse", "HEAD").decode("ascii").strip())

        hostile = {
            "GIT_DIR": str(shadow / ".git"),
            "GIT_WORK_TREE": str(root),
            "GIT_INDEX_FILE": str(shadow / ".git/index"),
            "GIT_CONFIG_COUNT": "1",
            "GIT_CONFIG_KEY_0": "core.worktree",
            "GIT_CONFIG_VALUE_0": str(root),
            "GIT_NO_REPLACE_OBJECTS": "0",
            "git_no_lazy_fetch": "0",
            "GIT_ALLOW_PROTOCOL": "file",
        }
        with mock.patch.dict(os.environ, hostile):
            # Raw Git accepts the requested top level but reads the shadow
            # commit, which omits the actual checkout's invalid tracked lock.
            self.assertEqual(Path(git(root, "rev-parse", "--show-toplevel").decode().strip()).resolve(), root)
            self.assertEqual(git(root, "rev-parse", "HEAD").decode("ascii").strip(), shadow_head)
            self.assertEqual(git(root, "ls-tree", "-rz", "--full-tree", shadow_head, "--", f"mods/demo/{LOCK}"), b"")
            with self.assertRaisesRegex(ValueError, "invalid .*module-lock"):
                pack_mod.check_test_fixture_includes(root, ["demo"])

        # Every actual fixture checkout mutation occurs outside the hostile
        # context; the shared isolation helper protects the owned caller.
        git(root, "checkout", "--detach", original)
        with (mock.patch.dict(os.environ, hostile),
              mock.patch.object(pack_mod.subprocess, "run", wraps=pack_mod.subprocess.run) as calls):
            receipt = pack_mod.check_test_fixture_includes(root, ["demo"])
        self.assertEqual(receipt["revision"], original)
        self.assertEqual(receipt["module_locks"], [{"crate": "demo", "status": "not_tracked"}])
        self.assertEqual(receipt["source_files"], 1)
        self.assertTrue(calls.call_args_list)
        redirected = {key.upper() for key in hostile} - {
            "GIT_NO_REPLACE_OBJECTS", "GIT_NO_LAZY_FETCH", "GIT_ALLOW_PROTOCOL",
        }
        for call in calls.call_args_list:
            env = call.kwargs["env"]
            self.assertFalse(redirected & {key.upper() for key in env})
            self.assertEqual(env["GIT_NO_REPLACE_OBJECTS"], "1")
            self.assertEqual(env["GIT_NO_LAZY_FETCH"], "1")
            self.assertEqual(env["GIT_ALLOW_PROTOCOL"], "")
            self.assertEqual(env["GIT_CONFIG_GLOBAL"], os.devnull)
            self.assertEqual(env["GIT_CONFIG_NOSYSTEM"], "1")
            self.assertEqual(env["GIT_OPTIONAL_LOCKS"], "0")
            self.assertEqual(env["GIT_TERMINAL_PROMPT"], "0")

    def _with_isolated_git_fixture(self, exercise):
        import subprocess

        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            caller, root = base / "caller", base / "fixture"
            template, config = base / "empty-template", base / "empty-gitconfig"
            for directory in (caller, root, template):
                directory.mkdir()
            config.write_bytes(b"")

            def isolated_git_env():
                # CWD is not sufficient when a caller has Git repository,
                # index, object-store or config overrides in its environment.
                env = {key: value for key, value in os.environ.items()
                       if not key.upper().startswith("GIT_")}
                env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=str(config),
                           GIT_TEMPLATE_DIR=str(template), GIT_TERMINAL_PROMPT="0")
                return env

            def git(repo, *args):
                return subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True).stdout

            # Both repositories are disposable. Ignore the real caller's Git
            # environment/config/templates even while constructing the sentinel.
            with mock.patch.dict(os.environ, isolated_git_env(), clear=True):
                git(caller, "init")
                git(caller, "config", "user.name", "Sentinel Test")
                git(caller, "config", "user.email", "sentinel@example.invalid")
                git(caller, "config", "core.autocrlf", "false")
                sentinel = caller / "sentinel.txt"
                sentinel.write_bytes(b"preserve caller\n")
                git(caller, "add", "sentinel.txt")
                git(caller, "commit", "-m", "owned caller sentinel")

                def caller_state():
                    return (
                        git(caller, "rev-parse", "HEAD"),
                        git(caller, "for-each-ref", "--format=%(refname) %(objectname)"),
                        git(caller, "--no-optional-locks", "status", "--porcelain=v1"),
                        (caller / ".git/config").read_bytes(),
                        (caller / ".git/index").read_bytes(),
                        sentinel.read_bytes(),
                    )

                before = caller_state()
                try:
                    with mock.patch.dict(os.environ, {
                        "GIT_DIR": str(caller / ".git"),
                        "GIT_WORK_TREE": str(caller),
                        "GIT_INDEX_FILE": str(caller / ".git/index"),
                        "GIT_OBJECT_DIRECTORY": str(caller / ".git/objects"),
                        "GIT_CONFIG_COUNT": "1",
                        "GIT_CONFIG_KEY_0": "user.name",
                        "GIT_CONFIG_VALUE_0": "Inherited Caller",
                    }):
                        # Apply the same isolation to the real preflight's Git
                        # subprocesses and to the fixture's mutating commands.
                        with mock.patch.dict(os.environ, isolated_git_env(), clear=True):
                            exercise(root)
                finally:
                    self.assertEqual(caller_state(), before)

    def _exercise_tracked_test_fixture_include_preflight(self, root):
        import subprocess
        from contextlib import redirect_stderr, redirect_stdout
        from io import StringIO

        def git(*args):
            return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True).stdout

        def write(path, text):
            dst = root / path
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(text.encode("utf-8"))
            return dst

        git("init")
        git("config", "user.name", "Fixture Test")
        git("config", "user.email", "fixture@example.invalid")
        git("config", "core.autocrlf", "false")
        for crate in ("alpha", "beta", "gamma"):
            write(f"mods/{crate}/Cargo.toml", '[package]\nname="' + crate + '"\n')
            write(f"mods/{crate}/src/lib.rs", (
                '/* outer /* nested */ include_bytes!("../../../tests/fixtures/not-real.json") */\n'
                '// include_str!("../../../tests/fixtures/not-real.json");\n'
                'let raw = r#"include_bytes!("../../../tests/fixtures/not-real.json")"#;\n'
                'let ordinary = "include_str!(\\"../../../tests/fixtures/not-real.json\\")";\n'
                'let quote = \'"\';\n'
                'include_bytes!(\n    "../../../tests/fixtures/real.json",\n);\n'
                'include_str!("../../../tests/fixtures/real.json");\n'
                'include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/other"));\n'
                'include_str!("../ordinary_resource.json");\n'))
        member = write("tests/fixtures/real.json", "{}\n")
        git("add", ".")
        git("commit", "-m", "tracked direct include test")
        original = git("rev-parse", "HEAD").decode("ascii").strip()
        receipt = pack_mod.check_test_fixture_includes(root, ["gamma,alpha", "beta"])
        self.assertEqual(receipt["crates"], ["alpha", "beta", "gamma"])
        self.assertEqual(receipt["source_files"], 3)
        self.assertEqual([row["path"] for row in receipt["fixtures"]], ["tests/fixtures/real.json"])
        self.assertEqual(len(receipt["fixtures"][0]["sites"]), 6)
        self.assertEqual(receipt["fixtures"][0]["bytes"], 3)
        self.assertEqual(len(receipt["unsupported_macros"]), 3)

        with mock.patch.object(pack_mod, "ROOT", root):
            with redirect_stdout(StringIO()) as log:
                self.assertEqual(pack_mod.main(["-c", "alpha", "--check-test-fixture-includes"]), 0)
            self.assertEqual(json.loads(log.getvalue())["source_files"], 1)
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as error:
                pack_mod.main(["-c", "alpha", "--check-test-fixture-includes", "--no-build"])
            self.assertEqual(error.exception.code, 2)

        member.unlink()
        with self.assertRaisesRegex(ValueError, "missing fixture preflight path.*real.json"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])
        member.write_bytes(b"[]\n")
        with self.assertRaisesRegex(ValueError, "bytes differ from selected HEAD.*real.json"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])
        member.write_bytes(b"{}\n")
        if os.name != "nt":
            directory = member.parent
            moved = directory.with_name("moved-fixtures")
            directory.rename(moved)
            directory.symlink_to(moved, target_is_directory=True)
            try:
                with self.assertRaisesRegex(ValueError, "linked or special.*directory"):
                    pack_mod.check_test_fixture_includes(root, ["alpha"])
            finally:
                directory.unlink()
                moved.rename(directory)
        git("rm", "--cached", "tests/fixtures/real.json")
        git("commit", "-m", "source graft omitted its test fixture")
        self.assertTrue(member.is_file())  # Present but not a committed dependency.
        with self.assertRaisesRegex(ValueError, "untracked or nonregular.*real.json"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])

        # A Git replacement can disguise the selected commit tree. The
        # preflight receipt must name the unreplaced exact HEAD object.
        replacement = git("rev-parse", "HEAD").decode("ascii").strip()
        member.unlink()
        git("checkout", "--detach", original)
        with mock.patch.dict(os.environ):
            os.environ.pop("GIT_NO_REPLACE_OBJECTS", None)
            git("replace", original, replacement)
            self.assertEqual(git("ls-tree", original, "--", "tests/fixtures/real.json"), b"")
            self.assertIn(b"tests/fixtures/real.json", git("--no-replace-objects", "ls-tree",
                                                             original, "--", "tests/fixtures/real.json"))
            receipt = pack_mod.check_test_fixture_includes(root, ["alpha"])
            self.assertEqual(receipt["revision"], original)
            self.assertEqual([row["path"] for row in receipt["fixtures"]], ["tests/fixtures/real.json"])

    def _exercise_tracked_generated_module_lock_preflight(self, root):
        import subprocess
        from port_modules import LOCK, RUST, OUTPUTS, port_sync

        def git(*args):
            return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True).stdout

        def write(path, data):
            target = root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            return target

        def member(crate, family, rules):
            prefix = f"mods/{crate}/"
            relative = RUST[family]
            source = write(prefix + relative, b"pub(crate) const RELEASED: u8 =\n    1;\n")
            declared = {}
            for name, value in rules.items():
                write(prefix + name, value)
                declared[name] = port_sync.digest(value)
            return source, dict(path=relative, sha256=port_sync.digest(source.read_bytes()),
                                rules=declared, resources={"resources/projected.json": "0" * 64})

        def lock(crate, rows):
            data = dict(format=1, package=crate, mods=[crate], sha256="1" * 64, modules=rows)
            write(f"mods/{crate}/{LOCK}", json.dumps(data).encode())

        git("init")
        git("config", "user.name", "Fixture Test")
        git("config", "user.email", "fixture@example.invalid")
        git("config", "core.autocrlf", "false")
        for crate in ("alpha", "beta", "gamma"):
            write(f"mods/{crate}/Cargo.toml", ('[package]\nname="' + crate + '"\n').encode())
            write(f"mods/{crate}/src/lib.rs", b"// selected source\n")
        # Exact current machine, settings and provider record shape. A resource
        # projection and a non-Rust family are intentionally not admitted here.
        alpha_source, machine = member("alpha", "machine", {"machine-rules.json": b"{}\r\n"})
        _, settings = member("gamma", "settings", {
            "settings-rules.json": b"{}\n", "settings-provider.json": b"{}\n"})
        alpha_rule = root / "mods/alpha/machine-rules.json"
        lock("alpha", {"machine": machine,
                       "colors": dict(path=OUTPUTS["colors"], sha256="2" * 64, rules={})})
        lock("gamma", {"settings": settings})
        git("add", ".")
        git("commit", "-m", "exact selected Rust and declared raw policy locks")
        original = git("rev-parse", "HEAD").decode("ascii").strip()
        # An untracked optional lock is not a declaration in the selected commit.
        write(f"mods/beta/{LOCK}", b"not a lock")
        receipt = pack_mod.check_test_fixture_includes(root, ["gamma,alpha", "beta"])
        rows = receipt["module_locks"]
        self.assertEqual([(row["crate"], row["status"]) for row in rows],
                         [("alpha", "checked"), ("beta", "not_tracked"), ("gamma", "checked")])
        self.assertEqual((rows[0]["rust_modules"], rows[0]["raw_rules"]), (1, 1))
        self.assertEqual(rows[0]["non_rust_excluded"], ["colors"])
        self.assertEqual((rows[2]["rust_modules"], rows[2]["raw_rules"]), (1, 2))
        self.assertIn("no resources", receipt["module_lock_scope"])

        def change(path, data, message):
            path.write_bytes(data)
            git("add", str(path.relative_to(root)))
            git("commit", "-m", message)

        def restore():
            git("checkout", "--detach", original)

        # The actual failure class: a newly committed formatted generated file
        # still has its previous digest in the selected tracked lock.
        change(alpha_source, b"pub(crate) const RELEASED: u8 = 1;\n", "stale generated")
        with self.assertRaisesRegex(ValueError, "generated module lock Rust digest mismatch.*release_"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])
        restore()
        change(alpha_rule, b"{\"changed\": true}\n", "stale rule")
        with self.assertRaisesRegex(ValueError, "generated module lock raw rule digest mismatch.*machine-rules"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])
        restore()
        git("rm", "--cached", str(alpha_rule.relative_to(root)))
        git("commit", "-m", "declared rule not tracked")
        self.assertTrue(alpha_rule.is_file())
        with self.assertRaisesRegex(ValueError, "untracked or nonregular.*machine-rules"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])
        alpha_rule.unlink()
        restore()
        git("rm", str(alpha_source.relative_to(root)))
        git("commit", "-m", "declared Rust output missing")
        with self.assertRaisesRegex(ValueError, "missing tracked generated Rust declared"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])
        restore()
        # A tracked missing lock is not the optional beta case.
        (root / f"mods/alpha/{LOCK}").unlink()
        with self.assertRaisesRegex(ValueError, "missing fixture preflight path.*module-lock"):
            pack_mod.check_test_fixture_includes(root, ["alpha"])

    def test_released_machine_recipe_fixture_include_sites(self):
        # Three existing independent mod consumers of the direct literal pattern.
        pairs = (
            ("mods/create/src/processing_recipes.rs",
             "tests/fixtures/machine-recipe-reload/data/create/recipe/mixing/andesite_alloy.json"),
            ("mods/createaddition/src/charging.rs",
             "tests/fixtures/machine-recipe-reload/data/createaddition/recipe/charging/electrify_gold_nugget.json"),
            ("mods/create-new-age/src/energising_recipes.rs",
             "tests/fixtures/machine-recipe-reload/data/create_new_age/recipe/energising/overcharged_diamond.json"),
        )
        for source, fixture in pairs:
            with self.subTest(source=source):
                sites, _ = pack_mod.literal_fixture_sites(
                    (pack_mod.ROOT / source).read_text(encoding="utf-8"), source)
                self.assertIn(fixture, {site["path"] for site in sites})
                self.assertTrue((pack_mod.ROOT / fixture).is_file())

    @staticmethod
    def sdk_worktree(root: Path):
        (root / "api/src").mkdir(parents=True)
        (root / "api/Cargo.toml").write_text(
            '[package]\nname="moddedmc-api"\nversion="1.0.0"\nedition.workspace=true\n',
            encoding="utf-8")
        (root / "api/src/lib.rs").write_text("pub fn x() -> u32 { 1 }\n", encoding="utf-8")
        (root / "api/src/abi.rs").write_text("pub const ABI_VERSION: u32 = 1;\n", encoding="utf-8")
        (root / "Cargo.toml").write_text(
            '[workspace]\nmembers=["api"]\n[workspace.package]\nedition="2024"\n'
            '[workspace.dependencies]\nmoddedmc-api={path="api"}\n'
            '[profile.pack]\ninherits="release"\n[profile.release]\nlto=false\n', encoding="utf-8")
        (root / "rust-toolchain.toml").write_text('[toolchain]\nchannel="1.100.0"\n', encoding="utf-8")

    def sdk_commands(self, target, calls, on_clean=None, wrong_build=False, *, environments=None):
        def run(cmd, *, cwd, env, **kwargs):
            calls.append(cmd)
            if environments is not None:
                environments.append(dict(env))
            if cmd == ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"]:
                package = dict(name="moddedmc-api", version="1.0.0", edition="2024", features={},
                               dependencies=[], source=None, manifest_path=str(cwd / "api/Cargo.toml"),
                               targets=[dict(kind=["lib"], src_path=str(cwd / "api/src/lib.rs"))])
                info = dict(workspace_root=str(cwd), target_directory=str(target),
                            build_directory=str(target / "other") if wrong_build else str(target),
                            packages=[package])
                return mock.Mock(stdout=json.dumps(info), stderr="", returncode=0)
            if cmd == ["cargo", "--version"]:
                return mock.Mock(stdout="cargo 1.100.0 (test)\n", stderr="", returncode=0)
            if cmd == ["rustc", "-vV"]:
                return mock.Mock(stdout="rustc 1.100.0 (test)\n", stderr="", returncode=0)
            if cmd == ["cargo", "+1.100.0", "clean", "--profile", "pack", "-p", "moddedmc-api"]:
                if on_clean:
                    on_clean()
                return mock.Mock(stdout="", stderr="synthetic package clean", returncode=0)
            if cmd[:3] == ["cargo", "build", "--profile"]:
                return mock.Mock(stdout="", stderr="", returncode=0)
            self.fail(f"unexpected Cargo call: {cmd}")
        return run

    def test_shared_sdk_guard_content_hit_across_worktrees_and_exact_package_miss(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        a, b, target = base / "first", base / "second", base / "target-app"
        self.sdk_worktree(a)
        self.sdk_worktree(b)
        (target / "pack").mkdir(parents=True)
        unrelated = target / "pack/unrelated.rlib"
        unrelated.write_bytes(b"preserve")
        env = {"CARGO_TARGET_DIR": str(target)}
        calls = []
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)):
            first = pack_mod.guard_shared_sdk_cache(a, "pack", env, explicit=True)
            self.assertEqual(first["cache"], "cleaned")
            (b / "docs.txt").write_text("other lane", encoding="utf-8")
            with (b / "Cargo.toml").open("a", encoding="utf-8") as manifest:
                manifest.write('[profile.release.package.other]\nopt-level=1\n')
            second = pack_mod.guard_shared_sdk_cache(b, "pack", env)
            self.assertEqual(second["cache"], "hit")
            self.assertEqual(first["source_sha256"], second["source_sha256"])
            self.assertEqual(first["build_context_sha256"], second["build_context_sha256"])
            flag_only = pack_mod.guard_shared_sdk_cache(
                b, "pack", dict(env, RUSTFLAGS="-C link-arg=-fuse-ld=mold"))
            self.assertEqual(flag_only["cache"], "hit")
            self.assertEqual(flag_only["source_sha256"], second["source_sha256"])
            self.assertNotEqual(flag_only["build_context_sha256"], second["build_context_sha256"])

            changed = b / "api/src/lib.rs"
            changed.write_text("pub fn x() -> u32 { 2 }\n", encoding="utf-8")
            os.utime(changed, (1, 1))  # Reproduce an older mtime despite different current bytes.
            third = pack_mod.guard_shared_sdk_cache(b, "pack", env)
            self.assertEqual(third["cache"], "cleaned")
            self.assertNotEqual(third["source_sha256"], second["source_sha256"])
            self.assertEqual(pack_mod.guard_shared_sdk_cache(b, "pack", env)["cache"], "hit")
            before = len(calls)
            self.assertIsNone(pack_mod.guard_shared_sdk_cache(a, "pack", {"CARGO_TARGET_DIR": str(a / "target")}))
            self.assertIsNone(pack_mod.guard_shared_sdk_cache(a, "dev-pack", env))
            self.assertEqual(len(calls), before)
        self.assertEqual([cmd for cmd in calls if "clean" in cmd],
                         [["cargo", "+1.100.0", "clean", "--profile", "pack", "-p", "moddedmc-api"]] * 2)
        self.assertEqual(unrelated.read_bytes(), b"preserve")
        self.assertFalse((target / pack_mod._SDK_LEASE).exists())
        empty = base / "fresh-target"
        empty_calls = []
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(empty, empty_calls)):
            receipt = pack_mod.guard_shared_sdk_cache(a, "pack", {"CARGO_TARGET_DIR": str(empty)})
            self.assertEqual(receipt["cache"], "empty")
        self.assertFalse(any("clean" in cmd for cmd in empty_calls))

    def test_shared_sdk_guard_rejects_missing_source_wrong_target_and_publication_race(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        root, target = base / "checkout", base / "target-app"
        self.sdk_worktree(root)
        (target / "pack").mkdir(parents=True)
        env = {"CARGO_TARGET_DIR": str(target)}
        calls = []
        stamp = target / pack_mod._SDK_STAMP
        source = root / "api/src/lib.rs"
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls, wrong_build=True)):
            with self.assertRaisesRegex(ValueError, "target/build directory"):
                pack_mod.guard_shared_sdk_cache(root, "pack", env)
        original = source.read_bytes()
        source.unlink()
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)):
            with self.assertRaisesRegex(ValueError, "dependency-free shared SDK source"):
                pack_mod.guard_shared_sdk_cache(root, "pack", env)
        self.assertFalse(any("clean" in cmd for cmd in calls))
        source.write_bytes(original)

        def mutate_source():
            source.write_text("pub fn x() -> u32 { 3 }\n", encoding="utf-8")
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls, mutate_source)):
            with self.assertRaisesRegex(ValueError, "changed during targeted invalidation"):
                pack_mod.guard_shared_sdk_cache(root, "pack", env)
        self.assertFalse(stamp.exists())
        self.assertFalse((target / pack_mod._SDK_LEASE).exists())
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)):
            self.assertEqual(pack_mod.guard_shared_sdk_cache(root, "pack", env)["cache"], "cleaned")
        canonical = stamp.read_bytes()
        for invalid in (b" " + canonical, canonical.replace(b'"format":1', b'"format":1,"format":1')):
            stamp.write_bytes(invalid)
            with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)):
                before = sum("clean" in cmd for cmd in calls)
                with self.assertRaisesRegex(ValueError, "noncanonical shared SDK source receipt"):
                    pack_mod.guard_shared_sdk_cache(root, "pack", env)
                self.assertEqual(sum("clean" in cmd for cmd in calls), before)
            self.assertEqual(stamp.read_bytes(), invalid)
        stamp.write_bytes(canonical)

        source.write_text("pub fn x() -> u32 { 4 }\n", encoding="utf-8")
        replace = os.replace

        def remove_after_publication(old, destination):
            replace(old, destination)
            if destination == stamp:
                source.unlink()

        with (mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)),
              mock.patch.object(pack_mod.os, "replace", side_effect=remove_after_publication)):
            with self.assertRaisesRegex(ValueError, "missing or linked shared SDK source"):
                pack_mod.guard_shared_sdk_cache(root, "pack", env)
        self.assertFalse(stamp.exists())
        self.assertFalse((target / pack_mod._SDK_LEASE).exists())
        source.write_text("pub fn x() -> u32 { 4 }\n", encoding="utf-8")
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)):
            self.assertEqual(pack_mod.guard_shared_sdk_cache(root, "pack", env)["cache"], "cleaned")
        source.write_text("pub fn x() -> u32 { 5 }\n", encoding="utf-8")

        def mutate_receipt():
            stamp.write_bytes(b"another writer")
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls, mutate_receipt)):
            with self.assertRaisesRegex(ValueError, "changed during targeted invalidation"):
                pack_mod.guard_shared_sdk_cache(root, "pack", env)
        self.assertEqual(stamp.read_bytes(), b"another writer")

        lease = target / pack_mod._SDK_LEASE
        lease.write_bytes(b"existing writer")
        with mock.patch.object(pack_mod.subprocess, "run", side_effect=self.sdk_commands(target, calls)):
            before = sum("clean" in cmd for cmd in calls)
            with self.assertRaises(FileExistsError):
                pack_mod.guard_shared_sdk_cache(root, "pack", env)
            self.assertEqual(sum("clean" in cmd for cmd in calls), before)
        self.assertEqual(lease.read_bytes(), b"existing writer")

    def test_shared_three_crate_pack_guards_once_and_no_build_never_changes_receipt(self):
        import io

        base = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        root, target = base / "checkout", base / "target-app"
        self.sdk_worktree(root)
        (target / "pack").mkdir(parents=True)
        _, _, pattern = pack_mod.host_lib_spec()
        for name in ("alpha", "beta", "gamma"):
            mod = root / "mods" / name
            mod.mkdir(parents=True)
            (mod / "Cargo.toml").write_text(f'[package]\nname="{name}"\nversion="1.0.0"\n', encoding="utf-8")
            (target / "pack" / pattern.format(stem=name)).write_bytes(name.encode())
        calls, environments = [], []
        settings = {"CARGO_TARGET_DIR": str(target), "MMC_PORT_FAST_LINKER": "1", "CARGO_BUILD_JOBS": "2"}
        with (mock.patch.dict(os.environ, settings, clear=True),
              mock.patch.object(pack_mod.shutil, "which",
                                side_effect=lambda name: "/usr/bin/mold" if name == "mold" else None)):
            effective = pack_mod._fast_linker_env()
            if os.name != "nt":
                self.assertEqual(effective["RUSTFLAGS"], "-C link-arg=-fuse-ld=mold")
            with (mock.patch.object(pack_mod.subprocess, "run",
                                    side_effect=self.sdk_commands(target, calls, environments=environments)),
                  mock.patch.object(pack_mod.sys, "stderr", io.StringIO()) as normal_log):
                outputs = pack_mod.pack_crates(crates=["alpha", "beta", "gamma"], root=root,
                                                out_dir=root / "out", profile="pack")
            normal = json.loads(normal_log.getvalue())
            self.assertEqual(normal["cache"], "cleaned")
            self.assertTrue(all(env == effective for env in environments))
            self.assertEqual(len(outputs), 3)
            self.assertEqual([cmd for cmd in calls if "clean" in cmd],
                             [["cargo", "+1.100.0", "clean", "--profile", "pack", "-p", "moddedmc-api"]])
            self.assertEqual([cmd for cmd in calls if cmd[:2] == ["cargo", "build"]],
                             [["cargo", "build", "--profile", "pack", "-p", "alpha", "-p", "beta", "-p", "gamma"]])
            receipt = target / pack_mod._SDK_STAMP
            before = receipt.read_bytes()

            # The explicit guard must inspect the raw caller environment, just
            # as a subsequent manually issued Cargo command would use it.
            direct_calls, direct_envs = [], []
            with (mock.patch.object(pack_mod, "ROOT", root),
                  mock.patch.object(pack_mod.subprocess, "run",
                                    side_effect=self.sdk_commands(target, direct_calls, environments=direct_envs)),
                  mock.patch.object(pack_mod.sys, "stdout", io.StringIO()) as direct_log):
                self.assertEqual(pack_mod.main(["--guard-shared-sdk-cache", "--profile", "pack"]), 0)
            direct = json.loads(direct_log.getvalue())
            self.assertEqual(direct["cache"], "hit")
            self.assertEqual(direct["source_sha256"], normal["source_sha256"])
            self.assertTrue(all(env == settings for env in direct_envs))
            self.assertNotIn("RUSTFLAGS", os.environ)
            if os.name != "nt":
                self.assertNotEqual(direct["build_context_sha256"], normal["build_context_sha256"])
            self.assertFalse(any("clean" in cmd for cmd in direct_calls))
            self.assertEqual(receipt.read_bytes(), before)

            with mock.patch.object(pack_mod.subprocess, "run") as run:
                pack_mod.pack_crate(crate="alpha", root=root, out_dir=root / "repack", profile="pack", no_build=True)
                run.assert_not_called()
            self.assertEqual(receipt.read_bytes(), before)

            # The existing multi-port trial path uses the same guard and the
            # already-built libraries, not an additional Cargo build per mod.
            import port_trial
            trial = root / "trial"
            trial.mkdir()
            trial_calls, trial_envs, packed = [], [], []

            def pack_script(shell, script, params, log, env):
                packed.append(params)

            with (mock.patch.object(port_trial, "ROOT", root),
                  mock.patch.object(port_trial, "run_script", pack_script),
                  mock.patch.object(port_trial, "_DEFAULT_RUN_SCRIPT", pack_script),
                  mock.patch.object(pack_mod.subprocess, "run",
                                    side_effect=self.sdk_commands(target, trial_calls, environments=trial_envs))):
                self.assertEqual(port_trial.build_workspace_mods(trial, ["alpha", "beta", "gamma"]), {})
            self.assertTrue(all(env == effective for env in trial_envs))
            self.assertEqual([cmd for cmd in trial_calls if "clean" in cmd], [])
            self.assertEqual([cmd for cmd in trial_calls if cmd[:2] == ["cargo", "build"]],
                             [["cargo", "build", "--profile", "pack", "-p", "alpha", "-p", "beta", "-p", "gamma"]])
            self.assertEqual([params[1] for params in packed], ["alpha", "beta", "gamma"])
            self.assertTrue(all("-NoBuild" in params for params in packed))
            trial_receipt = json.loads((trial / "_batch_cargo_build.log").read_text(encoding="utf-8"))
            self.assertEqual(trial_receipt["cache"], "hit")
            self.assertEqual(trial_receipt["source_sha256"], normal["source_sha256"])
            self.assertEqual(trial_receipt["build_context_sha256"], normal["build_context_sha256"])
            self.assertEqual(receipt.read_bytes(), before)

            local = root / "local-trial"
            local.mkdir()
            local_calls, local_envs = [], []
            with (mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": str(root / "target")}),
                  mock.patch.object(port_trial, "ROOT", root),
                  mock.patch.object(port_trial, "run_script", pack_script),
                  mock.patch.object(port_trial, "_DEFAULT_RUN_SCRIPT", pack_script),
                  mock.patch.object(pack_mod.subprocess, "run",
                                    side_effect=self.sdk_commands(target, local_calls, environments=local_envs))):
                self.assertEqual(port_trial.build_workspace_mods(local, ["alpha", "beta", "gamma"]), {})
                self.assertEqual(local_calls, [
                    ["cargo", "build", "--profile", "pack", "-p", "alpha", "-p", "beta", "-p", "gamma"]])
                self.assertEqual(local_envs, [dict(os.environ)])
            self.assertEqual(receipt.read_bytes(), before)


class RunPortTestsTests(unittest.TestCase):
    def test_discover_modules_finds_self(self) -> None:
        modules = run_port_tests.discover_modules()
        self.assertIn("test_port_fast_tooling", modules)



    def test_pack_crates_batches_single_cargo_build_and_honors_env_profile(self):
        import unittest.mock as mock
        import pack_mod

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "src" / "abi.rs").write_text(
                "pub const ABI_VERSION: u32 = 42;\n", encoding="utf-8"
            )
            target_dir = root / "target" / "dev-pack"
            target_dir.mkdir(parents=True)
            _, _, pat = pack_mod.host_lib_spec()
            for name in ("alpha", "beta"):
                croot = root / "mods" / name
                croot.mkdir(parents=True)
                (croot / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "1.0.0"\n', encoding="utf-8"
                )
                (target_dir / pat.format(stem=name)).write_bytes(b"fake-lib-" + name.encode())

            calls = []
            def fake_run(cmd, **kwargs):
                calls.append((cmd, kwargs.get("env")))
                return mock.Mock(returncode=0)

            out_dir = root / "out"
            with mock.patch.dict(os.environ, {"MMC_PORT_CARGO_PROFILE": "dev-pack", "CARGO_TARGET_DIR": str(root / "target")}, clear=False):
                with mock.patch.object(pack_mod.subprocess, "run", side_effect=fake_run):
                    outs = pack_mod.pack_crates(crates=["alpha,beta", "alpha"], root=root, out_dir=out_dir)

            self.assertEqual(len(calls), 1)
            self.assertEqual(calls[0][0], ["cargo", "build", "--profile", "dev-pack", "-p", "alpha", "-p", "beta"])
            self.assertEqual([o.name for o in outs], ["alpha.mmc", "beta.mmc"])
            self.assertTrue(all(o.is_file() for o in outs))

    def test_fast_linker_env_respects_flag_and_existing_rustflags(self):
        import unittest.mock as mock
        import pack_mod

        with mock.patch.dict(os.environ, {"MMC_PORT_FAST_LINKER": "1", "RUSTFLAGS": ""}, clear=False):
            with mock.patch.object(pack_mod.shutil, "which", side_effect=lambda x: "/usr/bin/mold" if x == "mold" else None):
                env = pack_mod._fast_linker_env()
                if os.name != "nt":
                    self.assertIn("-C link-arg=-fuse-ld=mold", env["RUSTFLAGS"])

        with mock.patch.dict(os.environ, {"MMC_PORT_FAST_LINKER": "1", "RUSTFLAGS": "-C link-arg=-fuse-ld=lld"}, clear=False):
            env = pack_mod._fast_linker_env()
            if os.name != "nt":
                self.assertEqual(env["RUSTFLAGS"], "-C link-arg=-fuse-ld=lld")


if __name__ == "__main__":
    unittest.main()
