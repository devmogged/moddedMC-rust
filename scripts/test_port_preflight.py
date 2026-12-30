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



class SelectedWorktreeTests(unittest.TestCase):
    @staticmethod
    def _row_plan(rows, *, domain=None, sized_sha=None, binary=None, binary_sha=None, nested=None):
        import port_delta as delta

        thin = [{k: row[k] for k in ("path", "mode", "oid")} for row in rows]
        sized = [{k: row[k] for k in ("path", "mode", "oid", "bytes")} for row in rows]
        binary = binary if binary is not None else [
            row for row in sized if port_preflight._selected_worktree_binary_path(row["path"])]
        return dict(version=1, repo="devmogged/moddedMC-rust", roles={}, source_role="product",
                    selected_rows=rows, selected_union=domain or delta._cofit_union_domain(thin),
                    selected_sized_sha256=sized_sha or delta._public_rows_sha(sized),
                    control_metadata_sha256="0" * 64, control_overrides=[],
                    binary_rows=binary, binary_sha256=binary_sha or delta._public_rows_sha(binary),
                    git_text_rows=nested if nested is not None else [
                        row for row in thin if delta._cofit_git_text_path(row["path"])],
                    source_config_rows=[], extra_scripts=[], gitlinks=[], product_roots=[], witnesses={})

    def test_selected_source_real_glue_raptor_fluid_metadata_and_independent_pin(self):
        # Three actual distinct source metadata subsets, not auto-discovered
        # path selections: Create public PNG/Git text, Caves compile NBT,
        # and RS exact targeted Bot source/ordinary Rust/fixture. No media read.
        cases = json.loads(r'''[{"name":"glue","rows":[{"path":"app/.gitignore","mode":"100644","oid":"26579098199e991527a9e60619237601ebb60ecc","bytes":67},{"path":"mods/create/resources/assets/create/textures/block/factory_panel_connections_animated.png","mode":"100644","oid":"ca91d61b83914866bb5b7c02a0ba962ef0f04747","bytes":906},{"path":"mods/create/resources/assets/create/textures/block/factory_panel_connections_animated.png.mcmeta","mode":"100644","oid":"c6f8b9bd577c28e54c00f484c8bca2c983352cf2","bytes":68},{"path":"mods/create/src/glue.rs","mode":"100644","oid":"187c3b8614791517d4b285e37cde6100a289a7c2","bytes":23148}],"domain":{"rows":4,"path_mode_oid_json":{"bytes":531,"sha256":"213dbb122703890adb900edaea7a1a1268ca6fbc3e02a9a4e0d3058b6e2d1f1a"}},"sizeSha":"067698bf02b4b540f99cd1aa7173e6366281db236a64c6aed7c5c12abfa25848","binary":[{"path":"mods/create/resources/assets/create/textures/block/factory_panel_connections_animated.png","mode":"100644","oid":"ca91d61b83914866bb5b7c02a0ba962ef0f04747","bytes":906}],"binarySha":"1360d77843740797076d43304f0616abbef38ff4a77032356cafc908ec1a2b44","nested":[{"path":"app/.gitignore","mode":"100644","oid":"26579098199e991527a9e60619237601ebb60ecc"}]},{"name":"raptor","rows":[{"path":"engine/moddedmc-bot/src/main.rs","mode":"100644","oid":"324cbb6a4b347b95e90c9c88bc3e60875d1766aa","bytes":44389},{"path":"mods/alexscaves/src/worldgen/cabins/underground_cabin_0.nbt","mode":"100644","oid":"064d41db6dc190ce0a4348869b87a17c23367668","bytes":14111},{"path":"tests/scenarios/alexscaves-vallumraptor-ordinary-owner-defence-paid.txt","mode":"100644","oid":"e722537b90823475059588788cb824ed0ea48447","bytes":33370}],"domain":{"rows":3,"path_mode_oid_json":{"bytes":393,"sha256":"2c625648c5799e67c86cee6c0f6d42ab3cd9c3e25d96bc28cf4a3657cd7c36dc"}},"sizeSha":"4638a903b58a0cb42347f28e5fdbb9b3b29d16eef9996dbbbb4ae0740111bb71","binary":[{"path":"mods/alexscaves/src/worldgen/cabins/underground_cabin_0.nbt","mode":"100644","oid":"064d41db6dc190ce0a4348869b87a17c23367668","bytes":14111}],"binarySha":"8f248bc35c23e9143518c9bc9edbe10915f92875f4cb2b0d2344b2ffcf97c9df","nested":[]},{"name":"fluid","rows":[{"path":"engine/moddedmc-bot/src/actions.rs","mode":"100644","oid":"df2c1ac96fc002db3c637635d15e398cca941d81","bytes":54025,"sha256":"eac19e0fa0e61e8de62f8e6293e771c7360599599a3f61111e15df6727f310ce"},{"path":"mods/refinedstorage/src/bridge.rs","mode":"100644","oid":"0e544d8be05875c275b3f5148ac37b17611eb022","bytes":77978,"sha256":"0d11445bcbe2290ad5fe04770cfedf1ecf47060ca95de171ceb789a178c668ca"},{"path":"tests/scenarios/refinedstorage-fluid-grid-occupied-pitcher-paid.txt","mode":"100644","oid":"0e320ccd82238e60df8160a621a7cbf12efdc27c","bytes":28555,"sha256":"69465aae79c7e34e5ba309f0f62e997179f5053ad0f873618be4ce7a6eaec369"}],"domain":{"rows":3,"path_mode_oid_json":{"bytes":366,"sha256":"fc67abbd2218053cbd6bc86dc027f6fc63f6afdb6e66c8f594083336d9b4c4ec"}},"sizeSha":"933a6e4e7a83ecd374cc7849a5c1f0b6d53f83de1ffbb13a2a1b5ccae479aaa6","binary":[],"binarySha":"4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945","nested":[]}]''')
        for case in cases:
            with self.subTest(case=case["name"]):
                plan = self._row_plan(case["rows"], domain=case["domain"], sized_sha=case["sizeSha"],
                                      binary=case["binary"], binary_sha=case["binarySha"],
                                      nested=case["nested"])
                rows, thin = port_preflight._selected_worktree_rows(plan)
                self.assertEqual(len(rows), len(case["rows"]))
                self.assertEqual([r["git_blob"] for r in rows], [r["oid"] for r in case["rows"]])
                incomplete = dict(plan, selected_rows=plan["selected_rows"][:-1])
                with self.assertRaises(ValueError):
                    port_preflight._selected_worktree_rows(incomplete)
                changed = json.loads(json.dumps(plan))
                changed["selected_rows"][0]["bytes"] += 1
                with self.assertRaisesRegex(ValueError, "sized row digest"):
                    port_preflight._selected_worktree_rows(changed)
                if case["binary"]:
                    with self.assertRaisesRegex(ValueError, "binary source data"):
                        port_preflight._selected_worktree_rows(dict(plan, binary_rows=[]))
                if case["nested"]:
                    with self.assertRaises(ValueError):
                        port_preflight._selected_worktree_rows(dict(plan, git_text_rows=[]))
        common_config = dict(path="engine/.cargo/config.toml", mode="100644",
                             oid="e4b166d943c7c90ccdb0668857ae745c17775884", bytes=162)
        common_text = dict(path="engine/moddedmc-bot/src/main.rs", mode="100644",
                           oid="324cbb6a4b347b95e90c9c88bc3e60875d1766aa", bytes=44389)
        common_plan = self._row_plan([common_config, common_text])
        with self.assertRaisesRegex(ValueError, "unapproved selected common"):
            port_preflight._selected_worktree_rows(common_plan)
        common_plan.update(source_role="control", source_config_rows=[common_config])
        self.assertEqual(len(port_preflight._selected_worktree_rows(common_plan)[0]), 2)
        for path in ("mods/create/resources/assets/create/sounds/example.ogg",
                     "mods/create/resources/assets/create/alternate/private.png",
                     "mods/create/.env", "tests/client/../outside.txt",
                     "engine/.cargo/other.toml"):
            row = dict(path=path, mode="100644", oid="a" * 40, bytes=1)
            with self.subTest(path=path), self.assertRaises(ValueError):
                port_preflight._selected_worktree_rows(self._row_plan([row]))

    def test_selected_standalone_real_holo_bot_monitor_targets_only(self):
        config = dict(path="engine/.cargo/config.toml", mode="100644",
                      oid="e4b166d943c7c90ccdb0668857ae745c17775884", bytes=162)
        control = dict(head="315f324a156e35c3c06831c638caa9a215326388",
                       rootTree="c5e48bd5433fed726991769da5226ac61b2d0d3f",
                       parents=["8810c291eb9f96c8046706e5f56ecd00e7828a28"], change_paths=[])
        # Exact public metadata subsets from the three isolated old-C target
        # commits, all direct single children; no project execution here.
        cases = json.loads(r'''[{"name":"holo","head":"c64b055214ecd2519267a92bb39eb468197b19e2","tree":"09be0642a119fb598c423b13136e517a1528974c","rows":[{"path":"api/src/abi.rs","mode":"100644","oid":"603d2d6e094d406667823b9bdc6e2b2d19d6ff0d","bytes":636769,"sha256":"7e3e6e72298ddeef1b106453f3b6759899383ba65da1a22d8fbb1b403bfd02e2"},{"path":"api/src/mobs.rs","mode":"100644","oid":"3bdd33b451cc72b38a60ed778108ee4250079996","bytes":192043,"sha256":"cde7f45323133bf3fe8d2084b70f6104313a209ee11623e8b385c2bddc86c448"},{"path":"engine/moddedmc-host/src/interfaces.rs","mode":"100644","oid":"2fad38bdb5c84590c92b2e872edabc784349aa5f","bytes":121168,"sha256":"d6bc2d9b6a84b7b8431c487784d8587f63e760adcfc8270165de38cedec7141d"},{"path":"engine/moddedmc-host/src/mobs.rs","mode":"100644","oid":"eda3c8090270bc239b30cb5b378f36f298930bda","bytes":231128,"sha256":"e4ab622dcb896aa057cd5a00072d5632f9b1fc9c011bab52aad134119f4c0c7c"}]},{"name":"bot","head":"ca545b6ecfc679c1ad7fab03720dc1db08f78f2f","tree":"895099c794193f62968cf6de8bb1e869d95b0799","rows":[{"path":"engine/moddedmc-bot/src/actions.rs","mode":"100644","oid":"df2c1ac96fc002db3c637635d15e398cca941d81","bytes":54025,"sha256":"eac19e0fa0e61e8de62f8e6293e771c7360599599a3f61111e15df6727f310ce"},{"path":"engine/moddedmc-bot/src/inventory.rs","mode":"100644","oid":"d5a9b02b8a8be097148324de827e0bce0121ae10","bytes":29193,"sha256":"605bc3e536489030b473c8df0d77cb4f97f3a1cc644f79b95c80ae2788732e8d"},{"path":"engine/moddedmc-bot/src/main.rs","mode":"100644","oid":"b6a21c36feba581a9f47bbcd6b9e2424d791cb9b","bytes":47845,"sha256":"69282937f147ff721c59c0c21b3c6bdde4daedbfe5b3a25728ddd76bbaa4b389"},{"path":"engine/moddedmc-bot/src/movement.rs","mode":"100644","oid":"a9d1918a3290470cf5318258bcddf845150298b0","bytes":37863,"sha256":"ce2a46991fb3ad4eb636ce5733dca6402526922daaf46381197f8ce716957540"}]},{"name":"monitor","head":"ada6f4f69cae3a523e5ce4ffd1e8780c024cdedf","tree":"8e604e4a0f516ec2eb1db9bce58c5820a94290a2","rows":[{"path":"api/src/containers.rs","mode":"100644","oid":"4884e1095c28ea9433111519ab960ff381e424b0","bytes":159419,"sha256":"075591b25464cda9ecd34aec802b2c6133ac765ce53408624433f69c0856e60b"},{"path":"engine/moddedmc-host/src/containers/mixed/player_bucket_provider.rs","mode":"100644","oid":"1ddf1a8d3ccbcb8252cad20d73cb7ea63c9341b6","bytes":13626,"sha256":"df9398eda49cb786716fd3c6d2443c644a6c155765e008fa5297c00c347878e1"}]}]''')
        for case in cases:
            with self.subTest(target=case["name"]):
                rows = sorted(case["rows"] + [config], key=lambda r: r["path"])
                plan = self._row_plan(rows)
                target = dict(head=case["head"], rootTree=case["tree"],
                              parents=[control["head"]],
                              change_paths=[r["path"] for r in case["rows"]])
                plan.update(source_role="target", roles={"control": control, "target": target},
                            source_config_rows=[config])
                self.assertEqual(len(port_preflight._selected_worktree_rows(plan)[0]), len(rows))
                for bad in (
                    dict(plan, source_role="product", roles={"control": control, "product": target}),
                    dict(plan, roles={"control": control, "target": target, "product": target}),
                    dict(plan, roles={"control": control, "target": dict(target, parents=[])}),
                    dict(plan, roles={"control": control, "target": dict(target, change_paths=[
                        "engine/.cargo/config.toml"])}),
                    dict(plan, roles={"control": control, "target": dict(target, change_paths=[
                        "mods/create/src/lib.rs"])}),
                    dict(plan, roles={"control": control, "target": dict(target, change_paths=[
                        "api/src/../unsafe.rs"])}),
                    dict(plan, product_roots=["mods/create"]),
                    dict(plan, control_overrides=[config]),
                    dict(plan, witnesses={"target": []}),
                    dict(plan, source_config_rows=[]),
                ):
                    with self.assertRaises(ValueError):
                        port_preflight._selected_worktree_rows(bad)

    @unittest.skipUnless(os.name == "posix", "selected source materialization currently uses POSIX modes")
    def test_standalone_target_materializes_unchanged_config_and_all_target_changes(self):
        import port_delta as delta
        import subprocess

        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve() / "public-source"
            root.mkdir()

            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args]).decode().strip()

            def put(path, body):
                file = root / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(body)

            git("init", "-q")
            git("config", "user.name", "Source fixture")
            git("config", "user.email", "source-fixture@example.invalid")
            for name in sorted(delta._COFIT_CONTROL_ROOTS):
                body = (b"[submodule \"engine/pumpkin\"]\n\tpath=engine/pumpkin\n"
                        b"\turl=https://example.invalid/owner.git\n") if name == ".gitmodules" else b"# fixture\n"
                put(name, body)
            put("scripts/source.py", b"# old control\n")
            put("scripts/test_extra.py", b"# unchanged extra script\n")
            config = "engine/.cargo/config.toml"
            # Exact independently reviewed old app engine configuration.
            put(config, b'# One build cache for the engine workspace and the Pumpkin submodule. Separate target dirs\n'
                        b'# per workspace each grew to tens of GB.\n[build]\ntarget-dir = "target"\n')
            put("api/src/abi.rs", b"// old api\n")
            put("engine/moddedmc-host/src/mobs.rs", b"// old host\n")
            put("mods/other/src/unselected.rs", b"// intentionally not selected\n")
            git("add", ".")
            git("commit", "-qm", "initial fixture")
            owner = git("rev-parse", "HEAD")
            git("update-index", "--add", "--cacheinfo", f"160000,{owner},engine/pumpkin")
            git("commit", "-qm", "control fixture")
            control = git("rev-parse", "HEAD")
            control_tree = git("rev-parse", "HEAD^{tree}")
            control_paths = sorted(delta._COFIT_CONTROL_ROOTS | {"scripts/source.py"})
            old = delta._public_tree_entries(root, control, control_paths)
            custody = dict(head=control, tree=control_tree,
                           rows=[[p, old[p][2], old[p][3], hashlib.sha256((root / p).read_bytes()).hexdigest()]
                                 for p in control_paths])
            control_domain = delta._cofit_control_domains([
                dict(path=p, mode=old[p][0], blob=old[p][2], bytes=old[p][3])
                for p in control_paths])["control_full"]["digests"]["git_content_oid_size_tsv"]["sha256"]
            changed = ["api/src/abi.rs", "engine/moddedmc-host/src/mobs.rs"]
            for p in changed:
                put(p, b"// new exact target\n")
            git("add", "--", *changed)
            git("commit", "-qm", "standalone target")
            head, tree = git("rev-parse", "HEAD"), git("rev-parse", "HEAD^{tree}")
            selected = sorted(set(control_paths) | set(changed) | {config, "scripts/test_extra.py"})
            entries = delta._public_tree_entries(root, head, selected)
            rows = [dict(path=p, mode=entries[p][0], oid=entries[p][2], bytes=entries[p][3],
                         sha256=hashlib.sha256((root / p).read_bytes()).hexdigest()) for p in selected]
            config_row = next(r for r in rows if r["path"] == config)
            self.assertEqual(config_row["oid"], "e4b166d943c7c90ccdb0668857ae745c17775884")
            scope = dict(source_role="target", roles={
                "control": dict(head=control, rootTree=control_tree, parents=[owner], change_paths=[]),
                "target": dict(head=head, rootTree=tree, parents=[control], change_paths=changed),
            }, source_config_rows=[{k: config_row[k] for k in ("path", "mode", "oid", "bytes")}],
                control_metadata_sha256=control_domain, extra_scripts=["scripts/test_extra.py"],
                gitlinks=[dict(path="engine/pumpkin", oid=owner)])

            incomplete = self._row_plan([r for r in rows if r["path"] != changed[-1]])
            incomplete.update(scope)
            refused = root.parent / "wt-omitted-target"
            with self.assertRaisesRegex(ValueError, "omits an extant reviewed role change"):
                port_preflight.materialize_selected_worktree(root, refused, incomplete, custody)
            self.assertFalse(refused.exists())
            plan = self._row_plan(rows)
            plan.update(scope)
            destination = root.parent / "wt-standalone-target"
            report = port_preflight.materialize_selected_worktree(root, destination, plan, custody)
            self.assertEqual(report["source_role"], "target")
            self.assertEqual(report["head"], head)
            self.assertEqual(report["rootTree"], tree)
            self.assertEqual(report["selected_rows"], len(rows))
            self.assertTrue(report["sparse_git_status_clean"])
            self.assertFalse(report["owner_checkout_ready"])
            self.assertFalse(report["admission"])
            self.assertEqual((destination / config).read_bytes(), (root / config).read_bytes())
            self.assertFalse(any((destination / "engine/pumpkin").iterdir()))
            self.assertFalse((destination / "mods/other/src/unselected.rs").exists())
            for p in changed:
                self.assertEqual((destination / p).read_bytes(), (root / p).read_bytes())

    @unittest.skipUnless(os.name == "posix", "selected source materialization currently uses POSIX modes")
    def test_selected_worktree_materializes_only_reviewed_files_and_exact_index(self):
        import port_delta as delta
        import subprocess

        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve() / "public-source"
            root.mkdir()

            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args]).decode().strip()

            git("init", "-q")
            git("config", "user.name", "Source fixture")
            git("config", "user.email", "source-fixture@example.invalid")

            def put(path, body, executable=False):
                out = root / path
                out.parent.mkdir(parents=True, exist_ok=True)
                out.write_bytes(body)
                if executable:
                    out.chmod(0o755)

            for name in sorted(delta._COFIT_CONTROL_ROOTS):
                body = (b"[submodule \"engine/pumpkin\"]\n\tpath=engine/pumpkin\n"
                        b"\turl=https://example.invalid/owner.git\n") if name == ".gitmodules" else b"# fixture\n"
                put(name, body)
            put("scripts/source.sh", b"#!/bin/sh\n", executable=True)
            put("mods/other/src/unselected.rs", b"// intentionally not selected\n")
            git("add", ".")
            git("commit", "-qm", "initial fixture")
            owner = git("rev-parse", "HEAD")
            git("update-index", "--add", "--cacheinfo", f"160000,{owner},engine/pumpkin")
            git("commit", "-qm", "control fixture")
            control = git("rev-parse", "HEAD")
            control_tree = git("rev-parse", "HEAD^{tree}")
            control_paths = sorted(delta._COFIT_CONTROL_ROOTS | {"scripts/source.sh"})
            old = delta._public_tree_entries(root, control, control_paths)
            custody = dict(head=control, tree=control_tree,
                           rows=[[path, old[path][2], old[path][3],
                                  hashlib.sha256((root / path).read_bytes()).hexdigest()]
                                 for path in control_paths])
            control_domain = delta._cofit_control_domains([
                dict(path=path, mode=old[path][0], blob=old[path][2], bytes=old[path][3])
                for path in control_paths])["control_full"]["digests"]["git_content_oid_size_tsv"]["sha256"]
            added = {
                "mods/create/src/lib.rs": b"// fixture only\n",
                "mods/create/resources/assets/create/textures/block/example.png": b"\x89PNG\r\n\x1a\nfixture",
                "mods/alexscaves/src/worldgen/cabin.nbt": b"\x0a\x00\x00\x00",
                "app/.gitignore": b"local-only\n",
                "engine/moddedmc-bot/src/actions.rs": b"// target witness fixture\n",
                "tests/scenarios/paired.txt": b"# selected fixture\n",
                "scripts/test_example.py": b"# additional exact source script\n",
            }
            for path, data in added.items():
                put(path, data)
            git("add", "--", *added.keys())
            git("commit", "-qm", "product fixture")
            head = git("rev-parse", "HEAD")
            tree = git("rev-parse", "HEAD^{tree}")
            selected = sorted(set(control_paths) | added.keys())
            entries = delta._public_tree_entries(root, head, selected)
            rows = [dict(path=p, mode=entries[p][0], oid=entries[p][2], bytes=entries[p][3],
                         sha256=hashlib.sha256((root / p).read_bytes()).hexdigest()) for p in selected]
            plan = self._row_plan(rows)
            plan.update(roles={
                "control": dict(head=control, rootTree=control_tree, parents=[owner], change_paths=[]),
                "product": dict(head=head, rootTree=tree, parents=[control], change_paths=sorted(added)),
            }, control_metadata_sha256=control_domain, extra_scripts=["scripts/test_example.py"],
                gitlinks=[dict(path="engine/pumpkin", oid=owner)],
                witnesses={"product": [{k: row[k] for k in ("path", "mode", "oid")}
                                         for row in rows if row["path"] == "engine/moddedmc-bot/src/actions.rs"]})

            # Actual partial stores emit the exact known inventory warning.
            # All fixture objects are already local, no network/fetch needed.
            git("config", "remote.origin.url", "https://github.com/devmogged/moddedMC-rust.git")
            git("config", "remote.origin.promisor", "true")
            git("config", "remote.origin.partialclonefilter", "blob:none")
            hook_marker = root.parent / "hook-ran"
            hook = root / ".git/hooks/post-index-change"
            hook.write_text(f"#!/bin/sh\nprintf marker > '{hook_marker}'\n", encoding="utf-8")
            hook.chmod(0o755)
            bad = json.loads(json.dumps(plan))
            bad["selected_rows"][-1]["sha256"] = "0" * 64
            refused = root.parent / "wt-refused"
            with self.assertRaisesRegex(ValueError, "byte/SHA-256"):
                port_preflight.materialize_selected_worktree(root, refused, bad, custody)
            self.assertFalse(refused.exists())
            missing_link = root.parent / "wt-missing-link"
            with self.assertRaisesRegex(ValueError, "undeclared or changed owner Gitlinks"):
                port_preflight.materialize_selected_worktree(root, missing_link, dict(plan, gitlinks=[]), custody)
            self.assertFalse(missing_link.exists())
            destination = root.parent / "wt-selected"
            report = port_preflight.materialize_selected_worktree(root, destination, plan, custody)
            self.assertTrue(report["content_verified"])
            self.assertTrue(report["git_membership_verified"])
            self.assertFalse(report["full_worktree_claim"])
            self.assertFalse(report["admission"])
            self.assertFalse(report["owner_checkout_ready"])
            self.assertEqual(report["head"], head)
            self.assertEqual(report["rootTree"], tree)
            self.assertEqual(report["selected_rows"], len(rows))
            self.assertEqual(report["selected_bytes"], sum(r["bytes"] for r in rows))
            self.assertEqual(report["skip_worktree_rows"], 1)
            self.assertEqual(report["index_rows"], len(rows) + 2)
            self.assertTrue((destination / "engine/pumpkin").is_dir())
            self.assertFalse(any((destination / "engine/pumpkin").iterdir()))
            self.assertTrue(report["sparse_git_status_clean"])
            self.assertFalse(hook_marker.exists())
            self.assertEqual(subprocess.check_output(["git", "-C", str(destination),
                                                     "-c", "core.hooksPath=/dev/null", "status",
                                                     "--porcelain=v1", "--untracked-files=normal",
                                                     "--ignore-submodules=none"]), b"")
            self.assertFalse(hook_marker.exists())
            self.assertFalse((destination / "mods/other/src/unselected.rs").exists())
            for row in rows:
                self.assertEqual((destination / row["path"]).read_bytes(), (root / row["path"]).read_bytes())
            self.assertEqual(os.stat(destination / "scripts/source.sh").st_mode & 0o777, 0o755)
            with self.assertRaisesRegex(ValueError, "already exists"):
                port_preflight.materialize_selected_worktree(root, destination, plan, custody)



class ThroughputPreflightAndPipelineTests(unittest.TestCase):
    def test_public_source_draft_reproduces_exact_manual_order_correction(self):
        # The actual Manual source transport red used these seven intact
        # selected rows in insertion order; the order-only correction passed.
        rows = [
            dict(path="mods/sophisticated-storage/src/controller.rs", mode="100644",
                 git_blob="e7aae42314e4f9bbe5519b1082cf38295e4c2722", bytes=23135,
                 sha256="3be669d6ddd768279b89f6417e2b3a5eebb34fb83f2d69498a2205975908c6af"),
            dict(path="mods/sophisticated-storage/src/automation.rs", mode="100644",
                 git_blob="edf712f9bc7e37d1e987785e6e81bd010b217f0b", bytes=44000,
                 sha256="46f8f69d3ac1b1e281674998d663af5631c8dbec2e7f432648e6235983fd36b1"),
            dict(path="mods/sophisticated-storage/src/compression.rs", mode="100644",
                 git_blob="16bafc64ec586cf127b0fc47da6dd2b8362c3c77", bytes=129175,
                 sha256="784a4b94a06c198f21a7a902e0e66999d51afbcba3d0abe31c1f16defcf40cb0"),
            dict(path="tests/scenarios/sophisticated-storage-controller-paired-intrinsic-rank-paid.txt", mode="100644",
                 git_blob="b65e028ef04c5bbf6009d4755b8061f518010c2a", bytes=77605,
                 sha256="6de22c800999fbdf4dcf5e18237327a75a702444e8204287da1a401a4c9be1c9"),
            dict(path="tests/client/sophisticated-storage-controller-paired-intrinsic-rank-paid.txt", mode="100644",
                 git_blob="9f23670957682e9154f9ceea9fccb813b0a46be9", bytes=77115,
                 sha256="44b039492e4248efd6f7e7c817186abd56ca39238a98a7f022a9f0829d0a3209"),
            dict(path="tests/scenarios/sophisticated-storage-controller-paired-intrinsic-hopper-paid.txt", mode="100644",
                 git_blob="b7a41e128733d5f8b2e3e1b5283b12e377a1d0cf", bytes=95225,
                 sha256="b48676ec95ee2ce4e94bc7f493ee5ead91bd69d3b8fd063ce7aa69461130a197"),
            dict(path="tests/client/sophisticated-storage-controller-paired-intrinsic-hopper-paid.txt", mode="100644",
                 git_blob="9fd3e75935def4404326c578e0fafa6e15c01216", bytes=86683,
                 sha256="94fb52e34224a7eef9cbfd2b079c5969d14e2896239a41a3611cb616a304404e"),
        ]
        candidate = dict(version=1, repo="devmogged/moddedMC-rust",
                         head="96f10a84c103969b79dbda694ea33b8ea092321b", rootTree="6c0137245a9fd4d5cb7bd2e37b0bff0413a2bdad", rows=rows)
        raw = json.dumps(candidate, separators=(",", ":")).encode("ascii")
        self.assertEqual((len(raw), hashlib.sha256(raw).hexdigest()),
                         (1811, "554799b8311764fbd8a8121f3294b83a7c7e1ce6f3e1739020668beeffaae7cc"))
        with self.assertRaisesRegex(ValueError, "unsafe or unordered"):
            port_preflight._public_source_rows(candidate)
        draft = port_preflight.canonical_public_source_draft(candidate)
        self.assertEqual((len(draft), hashlib.sha256(draft).hexdigest()),
                         (1811, "314cc637b62e84656f29eaefdc9b3d1738eaf0f2957b47023a4943629f9e3456"))
        self.assertEqual(port_preflight._public_source_rows(json.loads(draft)),
                         sorted(rows, key=lambda row: row["path"]))
        reordered = dict(reversed(list(candidate.items())))
        reordered["rows"] = [dict(reversed(list(row.items()))) for row in reversed(rows)]
        self.assertEqual(port_preflight.canonical_public_source_draft(reordered), draft)
        self.assertEqual(json.dumps(candidate, separators=(",", ":")).encode("ascii"), raw)

    def test_cofit_git_row_digests_keep_actual_selected_inventory_domains_distinct(self):
        import port_delta

        # Small exact metadata-only subsets of the independently measured
        # Create TSV and Storage/Backpacks crate JSON inventories. No bodies.
        cases = [
            ("create", [
                dict(path="mods/create/resources/assets/create/equipment/cardboard.json", mode="100644",
                     git_blob="68cee0f62fbab2a47ebe132e3d819620efdedcf5", bytes=188),
                dict(path="mods/create/resources/assets/create/equipment/copper_diving.json", mode="100644",
                     git_blob="aa47f4e59dbb2d9581777aaaf279ec19a2be1dcb", bytes=104),
                dict(path="mods/farmersdelight/resources/data/tconstruct/tags/item/seeds.json", mode="100644",
                     git_blob="1cdbb3e03124b126a2bf7612300d1240ae074450", bytes=49),
            ], {
                "git_tree_metadata_tsv": dict(bytes=363, sha256="6c4e2acd0dc59d6fb48640855d03f6d9cb61069f82ad8a2011d030101e855fad"),
                "git_content_oid_size_tsv": dict(bytes=348, sha256="e51007543b7370e2980d6fd3adc2d9db90a9a64ad69952fe76c964d0262dcecc"),
            }),
            ("storage", [
                dict(path="mods/sophisticated-storage/Cargo.toml", mode="100644",
                     git_blob="c94fd281ab1e58bc6414dc050e5710012798b1f0", bytes=656),
                dict(path="mods/sophisticated-storage/block-components-rules.json", mode="100644",
                     git_blob="91f03b9e57b0ce1cfa34698e9e9ac382d7a16d62", bytes=656),
                dict(path="mods/sophisticated-storage/block_defaults-rules.json", mode="100644",
                     git_blob="a49f4d8f9e05ee52c1441291f8633a885b729de2", bytes=656),
            ], {
                "crate_path_mode_blob_json": dict(bytes=378, sha256="c27b9ab94a85485461ab8e45f5e4320f248fa254bd9528dbb6739954dad91a69"),
                "crate_path_mode_blob_size_json": dict(bytes=414, sha256="17b16fed340213a3313835f2e467f2db3da2713f310811a97123a1524a1ac2f4"),
            }),
            ("refill", [
                dict(path="mods/sophisticated-backpacks/Cargo.toml", mode="100644",
                     git_blob="90fc2ecfdfb953f0aa8b94ed560ed9ee4a3ae362", bytes=634),
                dict(path="mods/sophisticated-backpacks/admission-rules.json", mode="100644",
                     git_blob="a35682aa63e19af490b9373d45cc659f24340a42", bytes=376),
                dict(path="mods/sophisticated-backpacks/crafting-material-releases.json", mode="100644",
                     git_blob="fe9a05316d20ea4b59c8c04dd3c6630a6be50750", bytes=589),
            ], {
                "crate_path_mode_blob_json": dict(bytes=383, sha256="b84c1af0932f52e0d9b1c8b19f2cadfe298d4f5a808ec0d3062eb1851600fbf3"),
                "crate_path_mode_blob_size_json": dict(bytes=419, sha256="950f835e534f7e40474629f1234259f155c4f51318f06b39179703503a0d7ef5"),
            }),
        ]
        for name, rows, expected in cases:
            with self.subTest(name=name):
                report = port_delta.cofit_git_row_digests(list(reversed(rows)))
                self.assertEqual(report["rows"], 3)
                self.assertEqual(report["blob_bytes"], sum(row["bytes"] for row in rows))
                self.assertEqual(report["input_oid_field"], "git_blob")
                self.assertFalse(report["git_membership_verified"] or report["content_verified"])
                self.assertEqual({key: report["digests"][key] for key in expected}, expected)
                self.assertEqual(len({pin["sha256"] for pin in report["digests"].values()}), 4)
                legacy = [{("blob" if k == "git_blob" else k): v for k, v in row.items()} for row in rows]
                self.assertEqual(port_delta.cofit_git_row_digests(legacy)["digests"], report["digests"])
        first = cases[0][1][0]
        for invalid in ([first, first], [first, dict(first, path=first["path"].replace("cardboard", "Cardboard"))],
                        [dict(first, mode="120000")], [dict(first, path="cache/private.json")],
                        [dict(first, path="mods/create/../file.json")], [dict(first, bytes=True)],
                        [first, dict(first, path="mods/create/src/other.rs", bytes=first["bytes"] + 1)],
                        [first, dict(path="mods/create/src/other.rs", mode="100644", blob="a" * 40, bytes=1)]):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_delta.cofit_git_row_digests(invalid)

    def test_scoped_metadata_contract_uses_real_controller_wire_domains(self):
        import copy
        import port_delta

        # Projected selected metadata from the actual Train A1 tuple/list
        # failure, Monitor A1 publication-key failure and RS/Tank count
        # domain failures. These are synthetic minimal documents, not the
        # whole original private controller receipts.
        stages = [
            ["source-only", 0], ["train-predeparture-next", 0],
            ["train-predeparture-slice", 0], ["predeparture-early-paired-syntax", 0],
            ["locks-and-test-fixture-includes", 0], ["strict", 0], ["pack", 0],
            ["predeparture-postkit-paired-syntax", 0], ["predeparture-native-prepare", 0],
            ["predeparture-native-run", 1],
        ]
        draft = "34ae691a1bad4985d3fa442ecadf655e157987fa"
        values = {
            "train": {"reviewed_predeparture_cold_refresh_pair": {
                "prior_actual_stages": stages}},
            "monitor": dict(normalDraft=draft, normalDraftAllRequiredGreen=True,
                            normalDraftProtectedMerged=False,
                            unrelated_note="not selected for the scoped binding"),
            "rs": dict(controlRows=340, selectedRows=1971),
            "common": dict(rows=353),
            # The separate Vesper status static review caught the old
            # Monitor driver pins before any provider run.
            "vesper": dict(source_bytes=51021,
                           source_sha256="75471baddc6ba8fd2be32b573d7b56c64511ff2b8fef69cdd8fb14e25d1ca250"),
            # Contact's actual repaired expected plan count was derived from
            # ten independently reviewed rows, not the stale literal eight.
            "plan": dict(rows=[dict(path=f"source-{index}.rs") for index in range(10)]),
        }
        inputs = {key: json.dumps(item).encode("utf-8") for key, item in values.items()}

        def receipt(label, fields):
            raw = inputs[label]
            return dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest(), fields=fields)

        declared = dict(version=1, repo="devmogged/moddedMC-rust", git={}, receipts={
            "train": receipt("train", {"prior_stages": {
                "path": ["reviewed_predeparture_cold_refresh_pair", "prior_actual_stages"],
                "equals": stages}}),
            "monitor": receipt("monitor", {
                "reviewed_draft": dict(path=["normalDraft"], equals=draft),
                "all_green": dict(path=["normalDraftAllRequiredGreen"], equals=True),
                "protected_merged": dict(path=["normalDraftProtectedMerged"], equals=False),
            }),
            "rs": receipt("rs", {
                "scripts": dict(path=["controlRows"], equals=340),
                "selected": dict(path=["selectedRows"], equals=1971),
            }),
            "common": receipt("common", {"full": dict(path=["rows"], equals=353)}),
            "vesper": receipt("vesper", {
                "driver_bytes": dict(path=["source_bytes"], equals=51021),
                "driver_sha": dict(path=["source_sha256"],
                                   equals="75471baddc6ba8fd2be32b573d7b56c64511ff2b8fef69cdd8fb14e25d1ca250"),
            }),
            "plan": receipt("plan", {"expected_count": dict(path=["rows"], count=True)}),
        })

        def bind(contract, raw_inputs=inputs):
            pin = hashlib.sha256(port_delta.canonical_scoped_metadata(contract)).hexdigest()
            return port_delta.scoped_controller_metadata_contract(
                None, contract, expected_sha256=pin, receipt_bytes=raw_inputs)

        with mock.patch.object(port_delta, "_public_git", side_effect=AssertionError("unexpected Git")):
            raw = bind(declared)
        bound = json.loads(raw)
        self.assertEqual(raw, port_delta.canonical_scoped_metadata(bound))
        self.assertEqual(raw, bind(dict(reversed(list(declared.items())))))
        self.assertNotIn(b"not selected for the scoped binding", raw)
        self.assertEqual(bound["receipts"]["train"]["values"]["prior_stages"], stages)
        self.assertEqual(bound["receipts"]["monitor"]["values"]["reviewed_draft"], draft)
        self.assertEqual(bound["receipts"]["rs"]["values"], {"scripts": 340, "selected": 1971})
        self.assertEqual(bound["receipts"]["common"]["values"]["full"], 353)
        self.assertEqual(bound["receipts"]["vesper"]["values"]["driver_bytes"], 51021)
        self.assertEqual(bound["receipts"]["plan"]["values"]["expected_count"], 10)
        for flag in ("admission", "content_verified", "runtime_verified", "provisioned"):
            self.assertIs(bound[flag], False)

        bad = copy.deepcopy(declared)
        bad["receipts"]["train"]["fields"]["prior_stages"]["equals"] = [tuple(stage) for stage in stages]
        with self.assertRaisesRegex(ValueError, "JSON-native types"):
            bind(bad)
        bad = copy.deepcopy(declared)
        bad["receipts"]["monitor"]["fields"]["reviewed_draft"]["path"] = ["normal_draft"]
        with self.assertRaisesRegex(ValueError, "missing literal field normal_draft"):
            bind(bad)
        for label, field, value in [
            ("rs", "scripts", 353), ("rs", "selected", 1973),
            ("monitor", "all_green", 1), ("common", "full", 353.0),
            ("vesper", "driver_bytes", 53311),
            ("vesper", "driver_sha", "7cb48476cecc01f26e1f5441ab27155d29b63c87a669825bfd0bf7aa9e6047a5"),
        ]:
            bad = copy.deepcopy(declared)
            bad["receipts"][label]["fields"][field]["equals"] = value
            with self.assertRaisesRegex(ValueError, "exact typed field mismatch"):
                bind(bad)
        bad = copy.deepcopy(declared)
        bad["receipts"]["plan"]["fields"]["expected_count"]["path"] = ["not_rows"]
        with self.assertRaisesRegex(ValueError, "missing literal field not_rows"):
            bind(bad)
        bad = copy.deepcopy(declared)
        bad["receipts"]["rs"]["fields"]["scripts"] = dict(path=["controlRows"], count=True)
        with self.assertRaisesRegex(ValueError, "countable JSON array"):
            bind(bad)

        with self.assertRaisesRegex(ValueError, "contract pin mismatch"):
            port_delta.scoped_controller_metadata_contract(
                None, declared, expected_sha256="0" * 64, receipt_bytes=inputs)
        with self.assertRaisesRegex(ValueError, "receipt labels"):
            bind(declared, dict(inputs, undeclared=b"{}"))
        bad = copy.deepcopy(declared)
        bad["version"] = True
        with self.assertRaisesRegex(ValueError, "contract shape"):
            bind(bad)
        bad = copy.deepcopy(declared)
        bad["receipts"]["monitor"]["bytes"] = port_delta.DEFAULT_MAX_RECEIPT_BYTES + 1
        with self.assertRaisesRegex(ValueError, "declaration or size"):
            bind(bad)
        with self.assertRaisesRegex(ValueError, "receipt hash"):
            bind(declared, dict(inputs, monitor=inputs["monitor"].replace(b"true", b"null", 1)))
        for invalid in (b'{"normalDraft": 1, "normalDraft": 2}',
                        b'{"normalDraft": NaN}', b'{"normalDraft": 1e999}'):
            bad = copy.deepcopy(declared)
            bad["receipts"]["monitor"]["bytes"] = len(invalid)
            bad["receipts"]["monitor"]["sha256"] = hashlib.sha256(invalid).hexdigest()
            with self.assertRaisesRegex(ValueError, "invalid or duplicate-key JSON receipt"):
                bind(bad, dict(inputs, monitor=invalid))

    def test_scoped_authoring_rejects_three_actual_copied_field_failure_forms(self):
        import copy
        import port_delta

        self.assertTrue(callable(getattr(port_delta, "scoped_controller_authoring_binding", None)),
                        "the scoped authoring binding is missing")
        # Small literal source/plan forms from real Stationary A1 next/slice,
        # Fluid A1 donor count and Lux A1 source-receipt/topic failures. The
        # content rows here are synthetic: actual strict Git/body gates stay
        # independent. No supplied script runs during the authoring check.
        stationary = ("A stationary Seat removes its empty carrier on the next tick, "
                      "or removes it if the supporting Seat is no longer present.")
        piston = ("Create uses released rider heights for seated Cats, Parrots, Wolves, Skeletons, "
                  "Frogs, Spiders and Packages, on placed and mounted seats.")
        lux_path = ("/content/mmc-public-pilot/cache/"
                    "encounters-lux-anti-cheese-current-lux-source/current-materialization-plan.json")
        galena_path = lux_path.replace("-lux-source/", "-galena-source/")
        drain = ("Drain edge parity for overflow, mixed-family and already-flowing or partly empty inlet reservoirs: "
                 "compare the release's 64-block work limit, original wet and dry bucket-pickup branches and fully "
                 "occupied lower liquid paths before asserting those edge cases match.")
        def pin(raw):
            return dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest())
        # Same 20-row shape as the independently reviewed Fluid plan, not
        # the old duplicated literal 18.
        donor = json.dumps(dict(version=1, repo="devmogged/moddedMC-rust", head="a" * 40,
                                rootTree="b" * 40,
                                rows=[dict(path=f"mods/example/source-{i}.rs") for i in range(20)])).encode()

        def prepare(module="create", topic=stationary, path=lux_path, direct=False, additional_receipts=()):
            prefix = (["python", "-B", "/content/wt-encounters-lux-anti-cheese-current-dec29/scripts/mmc_port.py"]
                      if direct else ["python", "-I", "-B", "-c", "reviewed inline wrapper text"])
            expected = dict(version=1, repo="devmogged/moddedMC-rust", module=module, topic=topic,
                            donor_head="a" * 40, donor_tree="b" * 40, donor_plan=pin(donor),
                            source_head="c" * 40, source_tree="d" * 40,
                            selected_domain_name="current_selected.path_mode_oid_json",
                            selected_domain=dict(rows=1973, bytes=285039,
                                                 sha256="a900c88bae7d3633915f313fb3b15a89f30eee545347794558611b4893ad6d33"),
                            cache_root="/content/mmc-public-pilot/cache", source_receipts=[path, *additional_receipts],
                            commands={name: dict(name=f"{name}-exact-unchecked", prefix=prefix,
                                                 options=[] if direct else ["--all"])
                                      for name in ("next", "slice")})
            expected_sha = pin(port_delta.canonical_scoped_metadata(expected))["sha256"]
            binding = port_delta.scoped_controller_authoring_binding(
                expected, expected_sha256=expected_sha, donor_plan_bytes=donor)
            meta = json.loads(binding)
            preamble = ("import json\nSCOPED_AUTHORING = json.loads(" + repr(binding.decode("ascii")) + ")\n"
                        "assert actual_head == SCOPED_AUTHORING['source_head']\n"
                        "assert actual_tree == SCOPED_AUTHORING['source_tree']\n"
                        "assert actual_rows == SCOPED_AUTHORING['donor_rows']\n"
                        "assert actual_domain == SCOPED_AUTHORING['selected_domain']\n")
            source = ("assert plan['head'] == SCOPED_AUTHORING['donor_head']\n"
                      "assert plan['rootTree'] == SCOPED_AUTHORING['donor_tree']\n"
                      "assert len(plan['rows']) == SCOPED_AUTHORING['donor_rows']\n")
            readback = ""
            for index in range(len(meta["source_receipts"])):
                source += (f"out{index} = Path(SCOPED_AUTHORING['source_receipts'][{index}])\n"
                           f"with out{index}.open('x') as f: f.write('actual receipt')\n")
                readback += (f"raw = get(D + SCOPED_AUTHORING['source_readbacks'][{index}], 1000)\n"
                             f"retain(SCOPED_AUTHORING['source_readbacks'][{index}], raw)\n")
            guard = "assert plan['source_receipts'] == SCOPED_AUTHORING['source_receipts']\n"
            roles = {label: (preamble + body).encode("ascii") for label, body in {
                "source": source, "controller": guard, "runner": guard, "status": readback}.items()}
            plan = dict(schema=1, source_receipts=meta["source_receipts"], source={**pin(roles["source"]),
                        "expected_tree": meta["source_tree"]}, stages=list(meta["stages"].values()))

            def verify(outer=plan, files=roles, file_pins=None):
                actual = copy.deepcopy(outer)
                actual["source"].update(pin(files["source"]))
                plan_raw = json.dumps(actual).encode()
                pins = {k: pin(v) for k, v in files.items()} | {"plan": pin(plan_raw)}
                return port_delta.verify_scoped_controller_authoring(
                    expected, expected_sha256=expected_sha, donor_plan_bytes=donor,
                    outer_plan_bytes=plan_raw, role_sources=files, file_pins=pins if file_pins is None else file_pins)

            return expected, expected_sha, binding, plan, roles, verify

        _, _, two, _, _, verify_two = prepare(additional_receipts=(
            "/content/mmc-public-pilot/cache/create-glue-distinct-offhand-preoverlay-cofit-5879-receipt.json",))
        self.assertEqual(len(json.loads(two)["source_readbacks"]), 2)
        self.assertEqual(verify_two(), two)
        _, _, binding, plan, roles, verify = prepare()
        self.assertEqual(json.loads(binding)["donor_rows"], 20)
        expected, expected_sha, binding, plan, roles, verify = prepare()
        plan_raw = json.dumps(plan).encode()
        self.assertEqual(port_delta.verify_scoped_controller_authoring_plan(
            expected, expected_sha256=expected_sha, donor_plan_bytes=donor,
            outer_plan_bytes=plan_raw, source_bytes=roles["source"],
            plan_pin=pin(plan_raw), source_pin=pin(roles["source"])), binding)
        with self.assertRaisesRegex(ValueError, "requires exact plan and all four role pins"):
            verify(file_pins={})
        with mock.patch.object(port_delta, "_public_git", side_effect=AssertionError("unexpected Git")):
            self.assertEqual(verify(), binding)
        for flag in ("admission", "content_verified", "runtime_verified", "provisioned"):
            self.assertIs(json.loads(binding)[flag], False)

        copied = copy.deepcopy(plan)
        for stage in copied["stages"]:
            # Stationary A1 generator wrote the new caption into module
            # argv[6] and retained the old Piston caption at argv[7].
            stage["argv"][6] = stationary
            stage["argv"][7] = piston
        with self.assertRaisesRegex(ValueError, "named command argv changed"):
            verify(outer=copied)
        bad_source = roles["source"].replace(b"len(plan['rows']) == SCOPED_AUTHORING['donor_rows']",
                                              b"len(plan['rows']) == 18")
        with self.assertRaisesRegex(ValueError, "source donor row guard"):
            verify(files=dict(roles, source=bad_source))
        with self.assertRaisesRegex(ValueError, "source donor row guard"):
            verify(files=dict(roles, source=roles["source"] + b"assert len(plan['rows']) == 18\n"))

        _, _, lux, plan, roles, verify = prepare("alexscaves", "@5a9eb21347ce", lux_path, True)
        self.assertEqual(verify(), lux)
        named_status = roles["status"].replace(
            b"raw = get(D + SCOPED_AUTHORING['source_readbacks'][0], 1000)\n"
            b"retain(SCOPED_AUTHORING['source_readbacks'][0], raw)",
            b"nm = SCOPED_AUTHORING['source_readbacks'][0]\nraw = get(D + nm, 1000)\nretain(nm, raw)")
        self.assertEqual(verify(files=dict(roles, status=named_status)), lux)
        old_path = copy.deepcopy(plan)
        old_path["source_receipts"] = [galena_path]
        with self.assertRaisesRegex(ValueError, "outer plan source identity or receipt paths"):
            verify(outer=old_path)
        old_topic = copy.deepcopy(plan)
        for stage in old_topic["stages"]:
            stage["argv"][-1] = drain
        with self.assertRaisesRegex(ValueError, "named command argv changed"):
            verify(outer=old_topic)
        stale_runner = roles["runner"].replace(b"plan['source_receipts'] == SCOPED_AUTHORING['source_receipts']",
                                                  f"plan['source_receipts'] == {[galena_path]!r}".encode("ascii"))
        with self.assertRaisesRegex(ValueError, "role source receipt guard"):
            verify(files=dict(roles, runner=stale_runner))
        stale_output = roles["source"].replace(b"Path(SCOPED_AUTHORING['source_receipts'][0])",
                                                f"Path({galena_path!r})".encode("ascii"))
        with self.assertRaisesRegex(ValueError, "source output path"):
            verify(files=dict(roles, source=stale_output))
        stale_status = roles["status"].replace(b"SCOPED_AUTHORING['source_readbacks'][0]",
                                                b"'source-other-receipt.json'")
        with self.assertRaisesRegex(ValueError, "status readback path"):
            verify(files=dict(roles, status=stale_status))

    def test_scoped_authoring_rejects_unpinned_or_ambiguous_role_inputs(self):
        import copy
        import port_delta

        self.assertTrue(callable(getattr(port_delta, "scoped_controller_authoring_binding", None)),
                        "the scoped authoring binding is missing")
        # The binding generator is intentionally not a generic Python audit
        # or command executor. Unreviewed literal domains and paths fail.
        donor = b'{"version":1,"repo":"devmogged/moddedMC-rust","head":"' + b"a" * 40 + (
            b'","rootTree":"' + b"b" * 40 + b'","rows":[{"path":"x"}]}')
        def pin(raw):
            return dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest())
        expected = dict(version=1, repo="devmogged/moddedMC-rust", module="create", topic="@254d5d26e17f",
                        donor_head="a" * 40, donor_tree="b" * 40, donor_plan=pin(donor),
                        source_head="c" * 40, source_tree="d" * 40,
                        selected_domain_name="current_selected.path_mode_oid_json",
                        selected_domain=dict(rows=1, bytes=1, sha256="e" * 64),
                        cache_root="/content/mmc-public-pilot/cache",
                        source_receipts=["/content/mmc-public-pilot/cache/one.json"], commands={})

        def draft(value=expected, raw=donor):
            return port_delta.scoped_controller_authoring_binding(
                value, expected_sha256=pin(port_delta.canonical_scoped_metadata(value))["sha256"],
                donor_plan_bytes=raw)

        binding = draft()
        self.assertEqual(json.loads(binding)["stages"], {})
        other_root = copy.deepcopy(expected)
        other_root["cache_root"] = "/mnt/reviewed-job-cache"
        other_root["source_receipts"] = ["/mnt/reviewed-job-cache/scope/current-source.json"]
        self.assertEqual(json.loads(draft(other_root))["source_receipts"], other_root["source_receipts"])
        for root in ("relative/cache", "/", "//server/cache", "/mnt/../cache", "/mnt/cache/", "/mnt//cache"):
            bad = copy.deepcopy(expected)
            bad["cache_root"] = root
            with self.assertRaisesRegex(ValueError, "normalized absolute POSIX cache root"):
                draft(bad)
        with self.assertRaisesRegex(ValueError, "input pin mismatch"):
            draft(raw=donor + b" ")
        for paths in [["/content/mmc-public-pilot/cache/../one.json"],
                      ["/content/mmc-public-pilot/cache/one.json", "/content/mmc-public-pilot/cache/a/one.json"],
                      ["/content/mmc-public-pilot/cache/one.json", "/content/mmc-public-pilot/cache/a/ONE.json"],
                      ["/tmp/one.json"]]:
            bad = copy.deepcopy(expected)
            bad["source_receipts"] = paths
            with self.assertRaisesRegex(ValueError, "receipt paths"):
                draft(bad)
        bad = copy.deepcopy(expected)
        bad["commands"] = {"next": dict(name="next", prefix=["python"], options=[])}
        with self.assertRaisesRegex(ValueError, "next/slice pair"):
            draft(bad)
        # Test the exact role shape in isolation as well as the end-to-end
        # authoring regression above; these are never executed.
        preamble = ("import json\nSCOPED_AUTHORING = json.loads(" + repr(binding.decode("ascii")) + ")\n"
                    "assert actual_head == SCOPED_AUTHORING['source_head']\n"
                    "assert actual_tree == SCOPED_AUTHORING['source_tree']\n"
                    "assert actual_count == SCOPED_AUTHORING['donor_rows']\n"
                    "assert actual_domain == SCOPED_AUTHORING['selected_domain']\n"
                    "assert plan['source_receipts'] == SCOPED_AUTHORING['source_receipts']\n")
        data = json.loads(binding)
        port_delta._scoped_authoring_role(preamble.encode(), binding, data, "runner")
        for extra in ["SCOPED_AUTHORING = {}\n", "SCOPED_AUTHORING['source_head'] = 'old'\n",
                      "x = SCOPED_AUTHORING[key]\n", "def f(SCOPED_AUTHORING): pass\n",
                      "SCOPED_AUTHORING['source_receipts'].append('wrong')\n"]:
            with self.assertRaisesRegex(ValueError, "scoped authoring"):
                port_delta._scoped_authoring_role((preamble + extra).encode(), binding, data, "runner")
        broken = preamble.replace("assert plan['source_receipts'] == SCOPED_AUTHORING['source_receipts']",
                                  "assert True or plan['source_receipts'] == SCOPED_AUTHORING['source_receipts']")
        with self.assertRaisesRegex(ValueError, "source receipt guard"):
            port_delta._scoped_authoring_role(broken.encode(), binding, data, "runner")

    def test_cofit_selected_nested_git_text_controls_are_exact_metadata_only(self):
        import copy
        import port_delta

        # Exact ten ordinary tracked mode/OID rows from actual Glue #5879's
        # unsafe-union rejection. The independent donor metadata matched all;
        # not a hidden workspace scan, not the separate old C custody.
        rows = [
            dict(path="app/.gitignore", mode="100644", oid="26579098199e991527a9e60619237601ebb60ecc"),
            dict(path="client-testkit/.gitignore", mode="100644", oid="3d50adb4b93ce7b38f9935e2e7a37cc46ffe764b"),
            dict(path="companion/.gitignore", mode="100644", oid="fe9871564eaa61b13323c57379a0af0db5ac2fef"),
            dict(path="mods/epic-knights/.gitignore", mode="100644", oid="9456767bf91fbd3edf9a4d67af984f9d5e03eba8"),
            dict(path="recompiler/fabric-shim/.gitignore", mode="100644", oid="9f2a078806e1b8600d753f53ee7437b168a1b55b"),
            dict(path="recompiler/fixtures/sethome/.gitignore", mode="100644", oid="21dbf1304bbfaf83fb5c9b43ad18cb7f2ba018b0"),
            dict(path="reference-client-testkit/.gitignore", mode="100644", oid="abc78ba75aadd92886791870acfb674e6143623b"),
            dict(path="reference-client-testkit/neo-26.1/.gitignore", mode="100644", oid="da88288c09e7f7deee5668818e055bf23bfbc391"),
            dict(path="site/.gitignore", mode="100644", oid="1f91fec8f03d3497d323b7fa653cdee748d284c9"),
            dict(path="tests/fixtures/host-resource-stack/.gitattributes", mode="100644", oid="eefd47e126a09de55fdc4340363b39b11ec335ed"),
        ]
        with self.assertRaisesRegex(ValueError, "unsafe, duplicate or case-aliased"):
            port_delta._cofit_union_rows(rows)
        self.assertTrue(hasattr(port_delta, "_cofit_git_text_controls"),
                        "explicit nested Git text control metadata is missing")
        expected = {row["path"]: (row["mode"], "blob", row["oid"], None) for row in rows}
        head = "b4361150db0014faed7972c708499f0611782479"
        root = Path("not-read-by-this-metadata-fixture")
        with mock.patch.object(port_delta, "_public_tree_entries", return_value=expected) as read:
            reviewed = port_delta._cofit_git_text_controls(root, head, list(reversed(rows)))
            read.assert_called_once_with(root, head, list(expected), include_sizes=False)
        self.assertEqual(reviewed, rows)
        self.assertEqual(port_delta._cofit_union_rows(rows, git_text_paths=set(expected)), rows)
        with self.assertRaisesRegex(ValueError, "unsafe, duplicate or case-aliased"):
            port_delta._cofit_union_rows(rows, git_text_paths=set(expected) - {rows[-1]["path"]})
        for path in ("app/.env", ".hidden/app/.gitignore", "app/../.gitignore", ".gitignore",
                     "scripts/nested/.gitignore", "app/.git/objects/.gitattributes"):
            bad = [dict(rows[0], path=path)]
            with mock.patch.object(port_delta, "_public_tree_entries", side_effect=AssertionError("unexpected Git")):
                with self.assertRaisesRegex(ValueError, "unsafe or duplicate nested Git text"):
                    port_delta._cofit_git_text_controls(root, head, bad)
            if path == ".gitignore":  # Existing fixed root control is not changed.
                self.assertEqual(port_delta._cofit_union_rows(bad), bad)
            else:
                with self.assertRaisesRegex(ValueError, "unsafe, duplicate or case-aliased"):
                    port_delta._cofit_union_rows(bad, git_text_paths={path})
        for change in (dict(mode="100755"), dict(mode="120000"), dict(oid="0" * 40)):
            bad = copy.deepcopy(rows)
            bad[0].update(change)
            with mock.patch.object(port_delta, "_public_tree_entries", return_value=expected):
                with self.assertRaisesRegex(ValueError, "unsafe or duplicate|exact donor Git metadata"):
                    port_delta._cofit_git_text_controls(root, head, bad)
        with self.assertRaisesRegex(ValueError, "unsafe or duplicate nested Git text"):
            port_delta._cofit_git_text_controls(root, head, rows + [dict(rows[0], path="APP/.gitignore")])

    def test_scoped_metadata_contract_binds_real_direct_git_relations(self):
        from test_port_fast_tooling import PackModTests
        PackModTests()._with_isolated_git_fixture(self._exercise_scoped_metadata_git)

    def _exercise_scoped_metadata_git(self, root):
        import copy
        import subprocess
        import port_delta

        def git(*args):
            return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True).stdout

        def oid(revision):
            return git("rev-parse", revision).decode("ascii").strip()

        git("init", "-b", "main")
        git("config", "user.name", "Metadata fixture")
        git("config", "user.email", "metadata@example.invalid")
        git("config", "core.autocrlf", "false")
        git("config", "gc.auto", "0")
        api = root / "api"
        api.mkdir()
        (api / "lib.rs").write_bytes(b"// previous API\n")
        nested = root / "shared" / "block-components"
        nested.mkdir(parents=True)
        (nested / "lib.rs").write_bytes(b"// exact shared dependency\n")
        git("add", ".")
        git("commit", "-m", "reviewed old control")
        old, old_api = oid("HEAD"), oid("HEAD:api")
        (api / "lib.rs").write_bytes(b"// selected current API\n")
        git("add", "api/lib.rs")
        git("commit", "-m", "reviewed direct selected product")
        product, tree, current_api = oid("HEAD"), oid("HEAD^{tree}"), oid("HEAD:api")
        wrong_parent = git("commit-tree", tree, "-p", product, "-m", "same tree, wrong parent").decode("ascii").strip()
        selected = dict(version=1, repo="devmogged/moddedMC-rust", receipts={}, git={
            "product": dict(head=product, tree=tree, parents=[old],
                            subtrees={"api": current_api,
                                      "shared/block-components": oid("HEAD:shared/block-components")}),
        })

        def bind(contract):
            pin = hashlib.sha256(port_delta.canonical_scoped_metadata(contract)).hexdigest()
            return json.loads(port_delta.scoped_controller_metadata_contract(
                root, contract, expected_sha256=pin, receipt_bytes={}))

        self.assertEqual(bind(selected)["git"], selected["git"])
        # A shallow boundary hides traversal parents, not the exact raw
        # commit header. The known direct parent pin remains verifiable.
        (root / ".git" / "shallow").write_bytes((product + "\n").encode("ascii"))
        self.assertEqual(bind(selected)["git"], selected["git"])
        # Actual Train used the correct product tree but a different
        # direct parent. A tree-only comparison silently accepts it.
        self.assertEqual(oid(f"{wrong_parent}^{{tree}}"), tree)
        bad = copy.deepcopy(selected)
        bad["git"]["product"]["head"] = wrong_parent
        with self.assertRaisesRegex(ValueError, "ordered direct parent mismatch"):
            bind(bad)
        # Actual Atla carried the previous narrower API tree rather than
        # the independently reviewed selected donor's dependency tree.
        bad = copy.deepcopy(selected)
        bad["git"]["product"]["subtrees"]["api"] = old_api
        with self.assertRaisesRegex(ValueError, "dependency tree mismatch: api"):
            bind(bad)
        bad = copy.deepcopy(selected)
        bad["git"]["product"]["subtrees"]["api/lib.rs"] = oid("HEAD:api/lib.rs")
        with self.assertRaisesRegex(ValueError, "dependency tree mismatch: api/lib.rs"):
            bind(bad)
        bad = copy.deepcopy(selected)
        bad["git"]["product"]["subtrees"]["api/../shared"] = current_api
        with self.assertRaisesRegex(ValueError, "unsafe or excessive"):
            bind(bad)
        bad = copy.deepcopy(selected)
        bad["git"]["product"]["tree"] = oid(f"{old}^{{tree}}")
        with self.assertRaisesRegex(ValueError, "root tree mismatch"):
            bind(bad)

    def test_cofit_scope_named_actual_control_and_selected_union_domains(self):
        import port_delta

        # Exact public current A4 control metadata subset. The full materializer
        # had 353 custody rows, but its product receipt had 340 scripts and
        # the separate 13 nonscript controls; those are different domains.
        rows = [
            dict(path=".agents/skills/moddedmc-port-importer/SKILL.md", mode="100644",
                 blob="3a5223b9240271ce05bd3b17915f6ce6cbd827f5", bytes=2908),
            dict(path=".cargo/config.toml", mode="100644",
                 blob="14967cc684b440fd00f9a53ebfbbd96db13614f2", bytes=108),
            dict(path=".gitattributes", mode="100644",
                 blob="4842a056c0954963130a9be0d0ecf28f7c37f0e0", bytes=105),
            dict(path=".gitignore", mode="100644",
                 blob="cdab010c622ca0a6de1d49901b803412eb0b97ad", bytes=63),
            dict(path=".gitmodules", mode="100644",
                 blob="ec6cac81f4404c2636847e74aa3dc6a1d2e574af", bytes=138),
            dict(path="AGENTS.md", mode="100644",
                 blob="1f37d5906c3589c7d5c3e46a8e76843f62013404", bytes=3434),
            dict(path="Cargo.lock", mode="100644",
                 blob="4e61e0705684939b29087672fb5c0a2d1f555baf", bytes=64181),
            dict(path="Cargo.toml", mode="100644",
                 blob="92380d011e8b660044f22f27c79396e671557b59", bytes=1514),
            dict(path="README.md", mode="100644",
                 blob="2b58673b5dcf7f2d6e22db20cf410e325af46b64", bytes=5736),
            dict(path="docs/CLIENT-HARNESS.md", mode="100644",
                 blob="ee3b8839907382659e4a8cfb3cad4f4c0f8b231b", bytes=62364),
            dict(path="docs/MECHANICS.md", mode="100644",
                 blob="d4af10a0a60a0a0c598701b457172a739498d0fe", bytes=735059),
            dict(path="docs/PORT-IMPORT.md", mode="100644",
                 blob="bd043abceaea5566626dc6f37c027f41a1b90a81", bytes=404295),
            dict(path="rust-toolchain.toml", mode="100644",
                 blob="c2f94870caf5132c46427436baddfead9d9ad32a", bytes=158),
            dict(path="scripts/port_delta.py", mode="100644",
                 blob="557243b2691770368e8b0d691d1324b7e748efc1", bytes=60001),
            dict(path="scripts/port_preflight.py", mode="100644",
                 blob="4460876e4eb2a0960396ce14c316018f95302c41", bytes=30608),
        ]
        expected = {
            "control_full": (15, 1370672, 1072,
                "29a2476a5fe4c9e66cf242266ff632840dde687dfe6aebfeecf9a97a3b51d982"),
            "control_scripts": (2, 90609, 156,
                "d7e9d5fea7562f2b0d8d8294e51c40a25dc3197636667e4eba7f834269b50534"),
            "control_non_scripts": (13, 1280063, 916,
                "4ca476c6bcdfd003d797f3a88e63b1b3e98297c3601d741e7827734ad647f6ed"),
        }
        for name, domain in port_delta._cofit_control_domains(rows).items():
            pin = domain["digests"]["git_content_oid_size_tsv"]
            self.assertEqual((domain["rows"], domain["blob_bytes"], pin["bytes"], pin["sha256"]),
                             expected[name])
            self.assertNotEqual(pin, domain["digests"]["git_tree_metadata_tsv"])

        # Current RS's original selected union accidentally included two
        # prior BP standalone module rows. Preserve separate path/mode/OID
        # encoding (not crate JSON with "blob") and the exact sorted subset.
        rows = [
            dict(path="mods/refinedstorage/src/lib.rs", mode="100644",
                 oid="f7e8736528db887006f69c68e0689822967a1cda"),
            dict(path="scripts/port_preflight.py", mode="100644",
                 oid="4460876e4eb2a0960396ce14c316018f95302c41"),
            dict(path="shared/sophisticated-linker-presentation.rs", mode="100644",
                 oid="8389e8d0d7de8377d73a03f9c4b061219a1e69ee"),
            dict(path="shared/sophisticated-water-wash.rs", mode="100644",
                 oid="4f94a2e23a3c15db4bd862f2d99de93a6723343a"),
        ]
        canonical = port_delta._cofit_union_rows(list(reversed(rows)))
        self.assertEqual(canonical, rows)
        self.assertEqual(port_delta._cofit_union_domain(canonical),
                         dict(rows=4, path_mode_oid_json=dict(bytes=441,
                             sha256="1e964f5f90ab1a34885b2094c2aa320b116722cb4162b0986b32e00069cf1f6c")))
        self.assertEqual(port_delta._cofit_union_domain(canonical[:2]),
                         dict(rows=2, path_mode_oid_json=dict(bytes=210,
                             sha256="11aec44ac40f2c01896f1b210a3d59c745f281eebdcbdeb303b7d4310dc0c778")))

    def test_cofit_scope_receipt_uses_only_explicit_current_product_and_controls(self):
        from test_port_fast_tooling import PackModTests
        PackModTests()._with_isolated_git_fixture(self._exercise_cofit_scope_receipt)

    def _exercise_cofit_scope_receipt(self, root):
        from contextlib import redirect_stdout
        import copy
        import io
        import subprocess
        import mmc_port
        import port_delta

        def git(*args):
            return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True).stdout

        def oid(revision):
            return git("rev-parse", revision).decode("ascii").strip()

        def write(files):
            for path, body in files.items():
                target = root / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(body)

        git("init", "-b", "main")
        git("config", "user.name", "Scope fixture")
        git("config", "user.email", "scope@example.invalid")
        git("config", "core.autocrlf", "false")
        git("config", "gc.auto", "0")
        control = {path: f"# fixture {path}\n".encode()
                   for path in sorted(port_delta._COFIT_CONTROL_ROOTS)}
        control.update({"scripts/a.py": b"# control a\n", "scripts/b.sh": b"# control b\n",
                        "scripts/config.toml": b"# control config\n"})
        write(dict(control, **{"scripts/test_excluded.py": b"# excluded test\n",
                              "scripts/excluded.mjs": b"// excluded control\n"}))
        git("add", ".")
        git("update-index", "--chmod=+x", "scripts/b.sh")
        git("commit", "-m", "independent control revision")
        control_head, control_tree = oid("HEAD"), oid("HEAD^{tree}")
        custody = dict(head=control_head, tree=control_tree, rows=[
            [path, oid(f"{control_head}:{path}"), len(body), hashlib.sha256(body).hexdigest()]
            for path, body in sorted(control.items())
        ])
        product = {
            "mods/demo/Cargo.toml": b'[package]\nname = "demo"\nversion = "1.0.0"\nedition = "2024"\n',
            "mods/demo/src/lib.rs": b'#[path = "../../../shared/demo-module.rs"]\nmod demo_module;\n',
            "mods/demo/src/local.rs": b"pub fn local() {}\n",
            "mods/demo/resources/data/demo/test.json": b"{}\n",
            "shared/demo-module.rs": b'#[path = "nested-helper.rs"]\nmod nested_helper;\n',
            "shared/nested-helper.rs": b"pub fn helper() {}\n",
            "shared/common/src/lib.rs": b"pub fn common() {}\n",
            "tests/scenarios/demo.txt": b"start\nstop\n",
        }
        unrelated = {"shared/unrelated-bp.rs": b"pub fn unrelated() {}\n",
                     "mods/other/src/lib.rs": b'#[path = "../../../shared/unrelated-bp.rs"]\nmod unrelated;\n',
                     "mods/demo/src/excluded.txt": b"unselected non-Rust local object\n",
                     "app/.gitignore": b"# reviewed nested text control\n",
                     "tests/fixtures/demo/.gitattributes": b"# reviewed nested text attributes\n"}
        write(dict(product, **unrelated))
        git("add", *product, *unrelated)
        git("commit", "-m", "exact selected product")
        head, tree = oid("HEAD"), oid("HEAD^{tree}")

        def row(path):
            mode = "100755" if path == "scripts/b.sh" else "100644"
            return dict(path=path, mode=mode, oid=oid(f"{head}:{path}"))

        by_path = {path: row(path) for path in sorted(set(control) | set(product))}
        scope = dict(version=1, repo="devmogged/moddedMC-rust", head=head, rootTree=tree,
                     control_custody=custody, product_roots=["mods/demo"],
                     selected_rows=list(reversed(list(by_path.values()))))
        resource = "mods/demo/resources/data/demo/test.json"
        inventory = [dict(path=resource, mode=by_path[resource]["mode"],
                          git_blob=by_path[resource]["oid"], bytes=len(product[resource]))]
        # Like independently selected current products on an older common
        # control revision, the donor may add a separately reviewed ledger row.
        ledger_path = "docs/MECHANICS.md"
        ledger_body = control[ledger_path] + b"- [ ] new selected product evidence\n"
        write({ledger_path: ledger_body})
        git("add", ledger_path)
        git("commit", "-m", "separate product ledger revision")
        ledger_head, ledger_tree = oid("HEAD"), oid("HEAD^{tree}")
        ledger = dict(path=ledger_path, mode="100644", oid=oid(f"{ledger_head}:{ledger_path}"),
                      bytes=len(ledger_body), sha256=hashlib.sha256(ledger_body).hexdigest())
        ledger_scope = copy.deepcopy(scope)
        ledger_scope.update(head=ledger_head, rootTree=ledger_tree, selected_product_ledger=ledger)
        ledger_scope["selected_rows"] = [
            dict(path=ledger_path, mode=ledger["mode"], oid=ledger["oid"])
            if r["path"] == ledger_path else r for r in ledger_scope["selected_rows"]
        ]
        # A cold partial store can lack excluded tracked bodies even when
        # the complete tree metadata and independently selected objects exist.
        def loose_object(path):
            value = oid(f"{head}:{path}")
            return root / ".git" / "objects" / value[:2] / value[2:]

        for path in ("scripts/test_excluded.py", "mods/demo/src/excluded.txt",
                     "app/.gitignore", "tests/fixtures/demo/.gitattributes"):
            loose_object(path).unlink()
            self.assertNotEqual(subprocess.run(["git", "cat-file", "-t", oid(f"{head}:{path}")],
                                               cwd=root, capture_output=True).returncode, 0)

        # These reads bind the explicit commit, never working-tree bodies.
        (root / "mods/demo/src/lib.rs").write_bytes(b"unrelated dirty bytes\n")
        refs = git("for-each-ref", "--format=%(refname) %(objectname)")
        index = (root / ".git/index").read_bytes()
        with mock.patch.object(port_preflight, "preflight_public_source") as admission, \
                mock.patch.object(port_preflight, "_public_source_fetch") as fetch:
            report = port_delta.cofit_scope_receipt(root, scope, inventory=inventory)
            self.assertFalse(any(report[key] for key in
                                 ("admission", "git_membership_verified", "content_verified", "provisioned")))
            domains = report["domains"]
            for name, paths in {
                "control_full": sorted(control),
                "control_scripts": sorted(p for p in control if p.startswith("scripts/")),
                "control_non_scripts": sorted(p for p in control if not p.startswith("scripts/")),
            }.items():
                raw = "".join(f'{p}\t{by_path[p]["mode"]}\t{by_path[p]["oid"]}\t{len(control[p])}\n'
                              for p in paths).encode("ascii")
                self.assertEqual(domains[name]["rows"], len(paths))
                self.assertEqual(domains[name]["digests"]["git_content_oid_size_tsv"],
                                 dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest()))
            union_raw = json.dumps(list(by_path.values()), separators=(",", ":")).encode("ascii")
            self.assertEqual(domains["selected_union"]["path_mode_oid_json"],
                             dict(bytes=len(union_raw), sha256=hashlib.sha256(union_raw).hexdigest()))
            self.assertEqual(domains["product_standalone_shared"]["paths"],
                             ["shared/demo-module.rs", "shared/nested-helper.rs"])
            self.assertEqual(domains["mod_inventory"], port_delta.cofit_git_row_digests(inventory))

            ledger_report = port_delta.cofit_scope_receipt(root, ledger_scope, inventory=inventory)
            ledger_domains = ledger_report["domains"]
            for name in ("control_full", "control_scripts", "control_non_scripts",
                         "mod_inventory", "product_standalone_shared"):
                self.assertEqual(ledger_domains[name], domains[name])
            self.assertFalse(any(ledger_report[key] for key in
                                 ("admission", "git_membership_verified", "content_verified", "provisioned")))
            selected_ledger = dict(mode="100644", oid=ledger["oid"], bytes=len(ledger_body),
                                   sha256=hashlib.sha256(ledger_body).hexdigest())
            old_ledger = dict(mode="100644", oid=by_path[ledger_path]["oid"], bytes=len(control[ledger_path]),
                              sha256=hashlib.sha256(control[ledger_path]).hexdigest())
            self.assertEqual(ledger_domains["selected_product_ledger"],
                             dict(path=ledger_path, control=old_ledger, selected=selected_ledger))
            new_union = json.dumps(sorted(ledger_scope["selected_rows"], key=lambda r: r["path"]),
                                   separators=(",", ":")).encode("ascii")
            self.assertEqual(ledger_domains["selected_union"]["path_mode_oid_json"],
                             dict(bytes=len(new_union), sha256=hashlib.sha256(new_union).hexdigest()))
            self.assertNotEqual(ledger_domains["selected_union"], domains["selected_union"])
            self.assertNotIn("selected_product_ledger", domains)

            # Tracked text-control blobs are absent from the partial store;
            # exact donor ls-tree mode/OID metadata still suffices here.
            text_rows = [row(p) for p in ("app/.gitignore", "tests/fixtures/demo/.gitattributes")]
            text_scope = copy.deepcopy(scope)
            text_scope["selected_rows"].extend(text_rows)
            with self.assertRaisesRegex(ValueError, "unsafe, duplicate or case-aliased"):
                port_delta.cofit_scope_receipt(root, text_scope, inventory=inventory)
            text_scope["selected_git_text_controls"] = text_rows
            text_report = port_delta.cofit_scope_receipt(root, text_scope, inventory=inventory)
            self.assertFalse(any(text_report[k] for k in
                                 ("admission", "git_membership_verified", "content_verified", "provisioned")))
            text_domains = text_report["domains"]
            self.assertEqual(text_domains["control_full"], domains["control_full"])
            self.assertEqual(text_domains["control_scripts"], domains["control_scripts"])
            self.assertEqual(text_domains["control_non_scripts"], domains["control_non_scripts"])
            raw = json.dumps(text_rows, separators=(",", ":"), ensure_ascii=True).encode("ascii")
            self.assertEqual(text_domains["selected_git_text_controls"], dict(
                paths=[r["path"] for r in text_rows], git_metadata_verified=True, rows=2,
                path_mode_oid_json=dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest())))
            self.assertNotIn("selected_git_text_controls", domains)
            missing = copy.deepcopy(text_scope)
            missing["selected_rows"] = [r for r in missing["selected_rows"] if r["path"] != text_rows[0]["path"]]
            with self.assertRaisesRegex(ValueError, "disagree with selected union"):
                port_delta.cofit_scope_receipt(root, missing, inventory=inventory)
            wrong = copy.deepcopy(text_scope)
            wrong["selected_git_text_controls"][0]["oid"] = "0" * 40
            with self.assertRaisesRegex(ValueError, "exact donor Git metadata"):
                port_delta.cofit_scope_receipt(root, wrong, inventory=inventory)

            def reject(revise, error, other_inventory=inventory, *, source_scope=scope):
                altered = copy.deepcopy(source_scope)
                revise(altered)
                with self.assertRaisesRegex(ValueError, error):
                    port_delta.cofit_scope_receipt(root, altered, inventory=other_inventory)

            def remove(path):
                return lambda s: s.update(selected_rows=[r for r in s["selected_rows"] if r["path"] != path])

            reject(lambda s: s["selected_rows"].append(row("shared/unrelated-bp.rs")), "unexpected=.*unrelated-bp")
            reject(remove("shared/nested-helper.rs"), "missing=.*nested-helper")
            reject(remove("mods/demo/src/local.rs"), "missing=.*local.rs")
            reject(lambda s: s["selected_rows"].append(dict(by_path["scripts/a.py"], path="scripts/A.py")),
                   "case-aliased")
            reject(lambda s: s["selected_rows"].append(row("scripts/test_excluded.py")), "unexpected=.*test_excluded")
            reject(lambda s: s["selected_rows"].append(row("scripts/excluded.mjs")), "unexpected=.*excluded.mjs")

            def remove_control(s, path):
                remove(path)(s)
                s["control_custody"]["rows"] = [r for r in s["control_custody"]["rows"] if r[0] != path]

            reject(lambda s: remove_control(s, "scripts/config.toml"), "missing=.*config.toml")
            reject(lambda s: remove_control(s, "docs/PORT-IMPORT.md"), "missing=.*PORT-IMPORT.md")
            reject(lambda s: s["control_custody"]["rows"][0].__setitem__(2, 999), "metadata does not match")
            reject(lambda s: next(r for r in s["selected_rows"] if r["path"] == "scripts/b.sh")
                   .__setitem__("mode", "100644"), "metadata does not match")
            reject(lambda s: None, "inventory disagrees",
                   [dict(inventory[0], path="mods/other/resources/test.json")])

            def change_ledger(s, **values):
                s["selected_product_ledger"].update(values)

            reject(lambda s: s.pop("selected_product_ledger"), "unsafe or changed selected cofit control",
                   source_scope=ledger_scope)
            reject(lambda s: change_ledger(s, path="docs/PORT-IMPORT.md"), "exact reviewed regular mechanics path",
                   source_scope=ledger_scope)
            reject(lambda s: change_ledger(s, mode="100755"), "exact reviewed regular mechanics path",
                   source_scope=ledger_scope)
            reject(remove(ledger_path), "disagrees with selected union", source_scope=ledger_scope)
            reject(lambda s: change_ledger(s, bytes=999), "exact donor Git metadata",
                   source_scope=ledger_scope)
            reject(lambda s: change_ledger(s, sha256="0" * 64), "exact body SHA-256",
                   source_scope=ledger_scope)

            def change_ledger_oid(s):
                change_ledger(s, oid="0" * 40)
                next(r for r in s["selected_rows"] if r["path"] == ledger_path)["oid"] = "0" * 40

            reject(change_ledger_oid, "exact donor Git metadata", source_scope=ledger_scope)
            reject(lambda s: s.update(head=head, rootTree=tree), "exact donor Git metadata",
                   source_scope=ledger_scope)
            reject(lambda s: next(r for r in s["selected_rows"] if r["path"] == "scripts/a.py")
                   .__setitem__("oid", "0" * 40), "unsafe or changed selected cofit control",
                   source_scope=ledger_scope)
            reject(lambda s: s.update(selected_product_ledger=dict(path=ledger_path, **old_ledger)),
                   "must differ from old control custody")

            # Same existing draft entrypoint, exact separate scope pin,
            # optional inventory, and no output if bound scope is wrong.
            with tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                inp, scope_file, inv_file = (directory / n for n in ("candidate.json", "scope.json", "inventory.json"))
                path = "mods/demo/src/lib.rs"
                candidate = dict(version=1, repo=scope["repo"], head=head, rootTree=tree, rows=[
                    dict(path=path, mode="100644", git_blob=by_path[path]["oid"], bytes=len(product[path]),
                         sha256=hashlib.sha256(product[path]).hexdigest())])

                def save(path, obj):
                    raw = json.dumps(obj).encode()
                    path.write_bytes(raw)
                    return hashlib.sha256(raw).hexdigest()

                inp_pin, scope_pin, inv_pin = save(inp, candidate), save(scope_file, scope), save(inv_file, inventory)

                # A separately reviewed exact helper file may be used with
                # immutable older controls. Its read-only cofit graph requires
                # no project imports, and must produce the same exact report.
                standalone = directory / "port_delta.py"
                standalone.write_bytes(Path(port_delta.__file__).read_bytes())
                script = (
                    "import json, runpy, sys\n"
                    "from pathlib import Path\n"
                    "helper = runpy.run_path(sys.argv[1], run_name='reviewed_cofit_tool')\n"
                    "scope = json.loads(Path(sys.argv[2]).read_bytes())\n"
                    "inventory = json.loads(Path(sys.argv[3]).read_bytes())\n"
                    "report = helper['cofit_scope_receipt'](Path(sys.argv[4]), scope, inventory=inventory)\n"
                    "assert not any(name.startswith('port_') for name in sys.modules)\n"
                    "print(json.dumps(report, sort_keys=True))\n"
                )
                isolated = subprocess.run(
                    [sys.executable, "-I", "-S", "-B", "-c", script, str(standalone),
                     str(scope_file), str(inv_file), str(root)],
                    cwd=directory, check=True, capture_output=True,
                )
                self.assertEqual(json.loads(isolated.stdout), report)
                self.assertFalse(isolated.stderr)

                def invoke(output, pin=scope_pin, candidate_digest=inp_pin):
                    args = ["preflight", str(inp), "--draft-input-sha256", candidate_digest,
                            "--draft-public-source-plan", str(output), "--cofit-inventory", str(inv_file),
                            "--cofit-inventory-sha256", inv_pin, "--cofit-scope", str(scope_file),
                            "--cofit-scope-sha256", pin, "--cofit-scope-root", str(root)]
                    with redirect_stdout(io.StringIO()) as out:
                        rc = mmc_port.main(args)
                    return rc, json.loads(out.getvalue())

                output = directory / "draft.json"
                rc, draft = invoke(output)
                self.assertEqual(rc, 0)
                self.assertEqual(draft["expected_cofit_scope"], dict(input_raw_sha256=scope_pin, **report))
                self.assertEqual(output.read_bytes(), port_preflight.canonical_public_source_draft(candidate))
                wrong = directory / "wrong.json"
                self.assertEqual(invoke(wrong, "0" * 64)[0], 1)
                self.assertFalse(wrong.exists())
                altered = copy.deepcopy(scope)
                altered["selected_rows"].append(row("shared/unrelated-bp.rs"))
                self.assertEqual(invoke(wrong, save(scope_file, altered))[0], 1)
                self.assertFalse(wrong.exists())

                ledger_pin = save(scope_file, ledger_scope)
                ledger_candidate_row = dict(path=ledger_path, mode=ledger["mode"], git_blob=ledger["oid"],
                                            bytes=ledger["bytes"], sha256=ledger["sha256"])
                ledger_candidate = dict(candidate, head=ledger_head, rootTree=ledger_tree,
                                        rows=[*candidate["rows"], ledger_candidate_row])
                ledger_output = directory / "ledger-draft.json"
                rc, draft = invoke(ledger_output, ledger_pin, save(inp, ledger_candidate))
                self.assertEqual(rc, 0)
                self.assertEqual(draft["expected_cofit_scope"],
                                 dict(input_raw_sha256=ledger_pin, **ledger_report))
                self.assertEqual(ledger_output.read_bytes(), port_preflight.canonical_public_source_draft(ledger_candidate))
                isolated_ledger = subprocess.run(isolated.args, cwd=directory, check=True, capture_output=True)
                self.assertEqual(json.loads(isolated_ledger.stdout), ledger_report)
                self.assertFalse(isolated_ledger.stderr)
                for invalid in (dict(ledger_candidate, rows=candidate["rows"]),
                                dict(ledger_candidate, rows=[*candidate["rows"],
                                     dict(ledger_candidate_row, sha256="0" * 64)]),
                                dict(ledger_candidate, head=head, rootTree=tree)):
                    rc, bad = invoke(wrong, ledger_pin, save(inp, invalid))
                    self.assertEqual(rc, 1)
                    self.assertIn("explicit candidate donor row", bad["error"])
                    self.assertFalse(wrong.exists())
            # Excluded blobs may be absent, but selected production control
            # and Rust objects must still be present with exact local sizes.
            for path in ("scripts/b.sh", "mods/demo/src/local.rs"):
                with self.subTest(missing_selected_object=path):
                    target = loose_object(path)
                    saved = target.read_bytes()
                    target.unlink()
                    try:
                        with self.assertRaisesRegex(ValueError, "cofit selected local Git object metadata unavailable"):
                            port_delta.cofit_scope_receipt(root, scope, inventory=inventory)
                    finally:
                        target.write_bytes(saved)
            admission.assert_not_called()
            fetch.assert_not_called()
        self.assertEqual(git("for-each-ref", "--format=%(refname) %(objectname)"), refs)
        self.assertEqual((root / ".git/index").read_bytes(), index)
        self.assertEqual((root / "mods/demo/src/lib.rs").read_bytes(), b"unrelated dirty bytes\n")

    def test_public_source_draft_writes_only_new_pinned_plan_and_optional_inventory(self):
        from contextlib import redirect_stderr, redirect_stdout
        import io
        import mmc_port
        import port_delta

        def pin(raw):
            return hashlib.sha256(raw).hexdigest()

        row = dict(path="mods/demo/src/z.rs", mode="100644", git_blob="a" * 40, bytes=3, sha256="b" * 64)
        earlier = dict(row, path="mods/demo/src/a.rs")
        candidate = dict(version=1, repo="devmogged/moddedMC-rust", head="c" * 40, rootTree="d" * 40,
                         rows=[row, earlier])
        inventory = [{k: v for k, v in row.items() if k != "sha256"}]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            inp, inv, output = (root / name for name in ("candidate.json", "inventory.json", "draft.json"))
            raw, inv_raw = (json.dumps(obj).encode() for obj in (candidate, inventory))
            inp.write_bytes(raw)
            inv.write_bytes(inv_raw)

            def invoke(target, digest=pin(raw), *, extra=None):
                args = [str(inp), "--draft-input-sha256", digest, "--draft-public-source-plan", str(target)]
                args += ["--cofit-inventory", str(inv), "--cofit-inventory-sha256", pin(inv_raw)] if extra is None else extra
                with redirect_stdout(io.StringIO()) as out:
                    rc = mmc_port.main(["preflight", *args])
                return rc, json.loads(out.getvalue())

            with mock.patch.object(port_delta, "_public_git") as git, \
                    mock.patch.object(port_preflight, "preflight_public_source") as admission, \
                    mock.patch.object(port_preflight, "_public_source_fetch") as fetch:
                rc, report = invoke(output)
                self.assertEqual(rc, 0)
                self.assertEqual(output.read_bytes(), port_preflight.canonical_public_source_draft(candidate))
                self.assertEqual(report["candidate_raw_sha256"], pin(raw))
                self.assertEqual(report["canonical_plan_raw_sha256"], pin(output.read_bytes()))
                self.assertEqual(report["canonical_plan_bytes"], len(output.read_bytes()))
                self.assertTrue(report["draft"] and report["rows_reordered"])
                self.assertFalse(any(report[key] for key in
                                     ("admission", "git_membership_verified", "content_verified", "provisioned")))
                self.assertEqual(report["expected_cofit_inventory"]["input_raw_sha256"], pin(inv_raw))
                self.assertEqual(report["expected_cofit_inventory"]["digests"],
                                 port_delta.cofit_git_row_digests(inventory)["digests"])
                plain = root / "plain-draft.json"
                rc, report = invoke(plain, extra=[])
                self.assertEqual(rc, 0)
                self.assertNotIn("expected_cofit_inventory", report)
                self.assertEqual(plain.read_bytes(), output.read_bytes())
                old = output.read_bytes()
                self.assertEqual(invoke(output)[0], 1)
                self.assertEqual(output.read_bytes(), old)
                collision = root / "collision.json"
                collision.write_bytes(b"do not overwrite")
                self.assertEqual(invoke(collision)[0], 1)
                self.assertEqual(collision.read_bytes(), b"do not overwrite")
                missing = root / "missing.json"
                self.assertEqual(invoke(missing, "0" * 64)[0], 1)
                self.assertEqual(invoke(missing, extra=["--cofit-inventory", str(inv),
                                                       "--cofit-inventory-sha256", "0" * 64])[0], 1)
                self.assertEqual(invoke(missing, extra=["--cofit-inventory", str(inv)])[0], 1)
                bad_inv = json.dumps(inventory + inventory).encode()
                inv.write_bytes(bad_inv)
                self.assertEqual(invoke(missing, extra=["--cofit-inventory", str(inv),
                                                       "--cofit-inventory-sha256", pin(bad_inv)])[0], 1)
                inv.write_bytes(inv_raw)
                self.assertFalse(missing.exists())
                # Declared bodies are never verified by the draft and cannot
                # skip regular strict donor admission or explicit review.
                for invalid in (dict(candidate, rows=[row, row]),
                                dict(candidate, rows=[dict(row, path="mods/demo/src/Z.rs"), row]),
                                dict(candidate, rows=[dict(row, path="mods/demo/src/music.ogg")]),
                                dict(candidate, rows=[row, dict(earlier, sha256="f" * 64)]),
                                dict(candidate, rows=[dict(row, bytes=True)])):
                    bad = json.dumps(invalid).encode()
                    inp.write_bytes(bad)
                    self.assertEqual(invoke(missing, pin(bad), extra=[])[0], 1)
                    self.assertFalse(missing.exists())
                bad = b'{"version": 1, "version": 1}'
                inp.write_bytes(bad)
                self.assertEqual(invoke(missing, pin(bad), extra=[])[0], 1)
                self.assertFalse(missing.exists())
                inp.write_bytes(raw)
                with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    invoke(missing, extra=["--provision-public-source"])
                git.assert_not_called()
                admission.assert_not_called()
                fetch.assert_not_called()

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
            generated = port_preflight.canonical_public_source_draft(dict(plan, rows=list(reversed(rows))))
            admitted = port_preflight.preflight_public_source(root, json.loads(generated))
            self.assertTrue(admitted["ok"])
            self.assertEqual(admitted["verified_rows"], 5)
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
