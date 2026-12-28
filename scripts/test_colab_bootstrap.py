"""Tests for Drive-free Modal Volume stock backup/recovery and zero-touch Colab bootstrap."""

import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest
from unittest import mock

import colab_bootstrap
import port_stock_inputs as stock


def _sha1(data: bytes) -> str:
    return hashlib.sha1(data).hexdigest()


def _seed_fake_stock_home(home: Path) -> tuple[bytes, bytes, dict[str, bytes]]:
    client_bytes = b"fake-26.4.1-client-jar-bytes"
    obj_a = b"sound-asset-a"
    obj_b = b"lang-asset-b"
    objects_map = {
        "a.ogg": {"hash": _sha1(obj_a), "size": len(obj_a)},
        "b.json": {"hash": _sha1(obj_b), "size": len(obj_b)},
    }
    index_bytes = json.dumps({"objects": objects_map}).encode("utf-8")

    loom = home / stock.LOOM
    (loom / "26.4.1").mkdir(parents=True, exist_ok=True)
    (loom / "26.4.1" / "minecraft-client.jar").write_bytes(client_bytes)
    (loom / "assets" / "indexes").mkdir(parents=True, exist_ok=True)
    (loom / "assets" / "indexes" / "26.4.1-36.json").write_bytes(index_bytes)
    for data in (obj_a, obj_b):
        h = _sha1(data)
        dst = loom / "assets" / "objects" / h[:2] / h
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(data)
    return client_bytes, index_bytes, {_sha1(obj_a): obj_a, _sha1(obj_b): obj_b}


class DriveFreeModalStockRecoveryTests(unittest.TestCase):
    def test_modal_volume_backup_and_drive_free_auto_recover_roundtrip(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            src_home = base / "src-home"
            dst_home = base / "fresh-vm-home"
            vol_store = base / "fake-modal-volume"
            src_home.mkdir(mode=0o700)
            dst_home.mkdir(mode=0o700)
            vol_store.mkdir(mode=0o700)

            client_bytes, index_bytes, _ = _seed_fake_stock_home(src_home)
            fake_client = ("26.4.1/minecraft-client.jar", len(client_bytes), _sha1(client_bytes))
            fake_index = ("assets/indexes/26.4.1-36.json", len(index_bytes), _sha1(index_bytes))

            seen_profiles: list[str | None] = []

            def fake_modal_run(cmd, env=None, capture_output=True, text=True, timeout=None):
                seen_profiles.append((env or {}).get("MODAL_PROFILE"))
                sub = cmd[1:]
                if sub[:2] == ["volume", "create"]:
                    return subprocess.CompletedProcess(cmd, 0, stdout="ok", stderr="")
                if sub[:3] == ["volume", "put", "--force"]:
                    _, _, _, _vol, local_f, rem_p = sub
                    target = vol_store / rem_p
                    target.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(local_f, target)
                    return subprocess.CompletedProcess(cmd, 0, stdout="uploaded", stderr="")
                if sub[:3] == ["volume", "get", "--force"]:
                    _, _, _, _vol, rem_p, local_dst = sub
                    src_f = vol_store / rem_p
                    if not src_f.is_file():
                        return subprocess.CompletedProcess(cmd, 1, stdout="", stderr="not found")
                    Path(local_dst).parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(src_f, local_dst)
                    return subprocess.CompletedProcess(cmd, 0, stdout="downloaded", stderr="")
                raise AssertionError(f"unexpected modal cmd: {cmd}")

            with (mock.patch.object(stock, "CLIENT", fake_client),
                  mock.patch.object(stock, "INDEX", fake_index),
                  mock.patch.object(stock, "_modal_cli_cmd", return_value=["modal"]),
                  mock.patch.object(stock.subprocess, "run", side_effect=fake_modal_run)):
                bak = stock.backup_to_modal_volume(
                    src_home, volume="mmc-stock-assets", profile="acct1",
                )
                self.assertEqual(bak["status"], "backed_up")
                self.assertEqual(bak["volume"], "mmc-stock-assets")
                self.assertEqual(bak["missing"], 0)
                self.assertEqual(len(bak["archive_sha256"]), 64)

                # Fresh wiped VM recovers 100% Drive-free from the private Modal Volume!
                rec = stock.auto_recover(
                    dst_home, modal_volume="mmc-stock-assets", modal_profile="acct1",
                )
                self.assertEqual(rec["status"], "ready")
                self.assertTrue(rec["recovered"])
                self.assertEqual(rec["source"], "modal_volume")
                self.assertEqual(rec["missing"], 0)
                self.assertEqual(rec["changed"], 0)
                self.assertTrue(all(p == "acct1" for p in seen_profiles))

                # Second call is an instant idempotent cache hit (zero Modal downloads).
                before_calls = len(seen_profiles)
                rec2 = stock.auto_recover(
                    dst_home, modal_volume="mmc-stock-assets", modal_profile="acct1",
                )
                self.assertTrue(rec2["already_ready"])
                self.assertEqual(len(seen_profiles), before_calls)

                # Tampered remote archive fails SHA-256 verification and leaves existing files intact!
                (vol_store / stock.DEFAULT_MODAL_STOCK_REMOTE_PATH).write_bytes(b"corrupted-bytes")
                corrupt_home = base / "corrupt-home"
                corrupt_home.mkdir(mode=0o700)
                sentinel = corrupt_home / stock.LOOM / "26.4.1" / "minecraft-client.jar"
                sentinel.parent.mkdir(parents=True, exist_ok=True)
                sentinel.write_bytes(b"existing-partial")
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    stock.auto_recover(
                        corrupt_home,
                        modal_volume="mmc-stock-assets",
                        modal_profile="acct1",
                        expected_sha256=bak["archive_sha256"],
                    )
                self.assertEqual(sentinel.read_bytes(), b"existing-partial")

    def test_colab_bootstrap_restores_single_line_and_b64_modal_secrets(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            # 1. Single-line space-collapsed secret paste (as Colab Secrets UI produces).
            h1 = base / "home1"
            h1.mkdir()
            single_line = '[acct1] token_id = "ak-1111111111" token_secret = "as-1111111111" active = true [acct2] token_id = "ak-2222222222" token_secret = "as-2222222222"'
            res1 = colab_bootstrap.restore_modal_config(
                home_dir=h1, routing_policy="modal_heavy_burst", raw_modal_toml=single_line,
            )
            self.assertTrue(res1["ok"])
            self.assertEqual(res1["profiles"], ["acct1", "acct2"])
            self.assertEqual(res1["modal_toml_source"], "secret_toml")
            cfg1 = json.loads((h1 / ".config" / "moddedmc" / "backends.json").read_text(encoding="utf-8"))
            self.assertEqual(cfg1["routing_policy"], "modal_heavy_burst")
            self.assertEqual(cfg1["modal"]["eligible_kinds"], ["stock", "build"])

            # 2. Base64-encoded secret restore.
            h2 = base / "home2"
            h2.mkdir()
            b64 = base64.b64encode(
                b'[acct1]\ntoken_id = "ak-aaaaaaaaaa"\ntoken_secret = "as-aaaaaaaaaa"\nactive = true\n'
            ).decode("ascii")
            res2 = colab_bootstrap.restore_modal_config(home_dir=h2, raw_modal_toml_b64=b64)
            self.assertTrue(res2["ok"])
            self.assertEqual(res2["profiles"], ["acct1"])
            self.assertEqual(res2["modal_toml_source"], "secret_b64")

    def test_prune_stale_worktrees_keeps_dirty_recent_and_queue_worktrees(self):
        # The body creates its own disposable pilot; keep prune and Git operations inside the cleaned environment.
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(lambda _root: self._exercise_prune_stale_worktrees_keeps_dirty_recent_and_queue_worktrees())

    def _exercise_prune_stale_worktrees_keeps_dirty_recent_and_queue_worktrees(self):
        with tempfile.TemporaryDirectory() as tmp:
            pilot = Path(tmp) / "pilot"
            pilot.mkdir()
            for name in ("wt-queue", "wt-old-clean", "wt-old-dirty", "wt-recent-clean"):
                d = pilot / name
                d.mkdir()
                subprocess.run(["git", "init", "-b", "main"], cwd=str(d), check=True, capture_output=True)
                subprocess.run(["git", "config", "user.email", "t@example.invalid"], cwd=str(d), check=True, capture_output=True)
                subprocess.run(["git", "config", "user.name", "T"], cwd=str(d), check=True, capture_output=True)
                (d / "a.txt").write_text("ok\n", encoding="utf-8")
                subprocess.run(["git", "add", "."], cwd=str(d), check=True, capture_output=True)
                subprocess.run(["git", "commit", "-m", "init"], cwd=str(d), check=True, capture_output=True)

            # Make wt-old-dirty dirty.
            (pilot / "wt-old-dirty" / "a.txt").write_text("uncommitted\n", encoding="utf-8")
            # Backdate old worktrees by 48 hours.
            old_ts = time.time() - 48 * 3600
            for name in ("wt-old-clean", "wt-old-dirty", "wt-queue"):
                os.utime(pilot / name, (old_ts, old_ts))

            dry = colab_bootstrap.prune_stale_worktrees(pilot, min_age_hours=12.0, apply=False)
            self.assertEqual(dry["candidates"], ["wt-old-clean"])
            self.assertEqual(dry["skipped_dirty"], ["wt-old-dirty"])
            self.assertEqual(dry["skipped_recent"], ["wt-recent-clean"])
            self.assertTrue((pilot / "wt-old-clean").is_dir())

            applied = colab_bootstrap.prune_stale_worktrees(pilot, min_age_hours=12.0, apply=True)
            self.assertEqual(applied["removed"], ["wt-old-clean"])
            self.assertFalse((pilot / "wt-old-clean").exists())
            self.assertTrue((pilot / "wt-old-dirty").is_dir())
            self.assertTrue((pilot / "wt-recent-clean").is_dir())
            self.assertTrue((pilot / "wt-queue").is_dir())

    def _init_prune_repo(self, repo):
        repo.mkdir(parents=True)
        for args in (["init", "-b", "main"], ["config", "user.name", "Fixture"],
                     ["config", "user.email", "fixture@example.invalid"],
                     ["config", "core.autocrlf", "false"]):
            subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True)
        (repo / "tracked.txt").write_bytes(b"original\n")
        for args in (["add", "tracked.txt"], ["commit", "-qm", "fixture"]):
            subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True)

    def test_prune_refuses_ambient_or_local_redirects_dirty_and_unverified_status(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_prune_checkout_identity)

    def _exercise_prune_checkout_identity(self, root):
        # The shared helper owns this second clean repository and verifies its
        # HEAD, refs, index, config, status and bytes again after our exercise.
        caller = root.parent / "caller"
        pilot = root / "pilot"
        entry = pilot / "wt-old"
        self._init_prune_repo(entry)
        entry.joinpath("tracked.txt").write_bytes(b"dirty\n")
        real_run = subprocess.run

        def refuse(*, failure=None, expect_status=True):
            observed_status = []

            def checked_run(argv, *args, **kwargs):
                env = kwargs["env"]
                self.assertFalse({"GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_CONFIG_COUNT"}
                                 & {key.upper() for key in env})
                self.assertEqual(env["GIT_CONFIG_GLOBAL"], os.devnull)
                self.assertEqual(env["GIT_NO_LAZY_FETCH"], "1")
                self.assertEqual(env["GIT_NO_REPLACE_OBJECTS"], "1")
                if "status" in argv:
                    observed_status.append(argv)
                    self.assertIn("--untracked-files=all", argv)
                    if failure == "error":
                        return subprocess.CompletedProcess(argv, 2, "", "status unavailable")
                    if failure == "timeout":
                        raise subprocess.TimeoutExpired(argv, 15)
                if "worktree" in argv and "remove" in argv:
                    raise AssertionError("unverified worktree must not be removed")
                return real_run(argv, *args, **kwargs)

            with (mock.patch.object(colab_bootstrap.subprocess, "run", side_effect=checked_run),
                  mock.patch.object(colab_bootstrap.shutil, "rmtree") as erase):
                report = colab_bootstrap.prune_stale_worktrees(pilot, min_age_hours=0, apply=True)
            erase.assert_not_called()
            self.assertEqual(report["candidates"], [])
            self.assertEqual(report["removed"], [])
            self.assertEqual(report["skipped_dirty"], ["wt-old"])
            self.assertEqual(bool(observed_status), expect_status)
            self.assertTrue(entry.is_dir())

        with mock.patch.dict(os.environ, {
            "GIT_DIR": str(caller / ".git"), "GIT_WORK_TREE": str(caller),
            "GIT_INDEX_FILE": str(caller / ".git/index"), "GIT_CONFIG_COUNT": "1",
            "GIT_CONFIG_KEY_0": "status.showUntrackedFiles", "GIT_CONFIG_VALUE_0": "no",
        }):
            refuse()
        self.assertEqual(entry.joinpath("tracked.txt").read_bytes(), b"dirty\n")

        entry.joinpath("tracked.txt").write_bytes(b"original\n")
        untracked = entry / "untracked.txt"
        untracked.write_bytes(b"preserve\n")
        real_run(["git", "config", "status.showUntrackedFiles", "no"], cwd=entry, check=True)
        refuse()
        self.assertEqual(untracked.read_bytes(), b"preserve\n")
        untracked.unlink()

        # Local core.worktree redirects are also not a proof of this checkout.
        real_run(["git", "config", "core.worktree", str(caller)], cwd=entry, check=True)
        refuse(expect_status=False)
        real_run(["git", "config", "--unset", "core.worktree"], cwd=entry, check=True)
        refuse(failure="error")
        refuse(failure="timeout")

        lock = entry / ".git/index.lock"
        lock.write_bytes(b"owned lock fixture")
        refuse(expect_status=False)
        self.assertEqual(lock.read_bytes(), b"owned lock fixture")
        lock.unlink()

        for flag in ("assume-unchanged", "skip-worktree"):
            real_run(["git", "update-index", f"--{flag}", "tracked.txt"], cwd=entry, check=True)
            entry.joinpath("tracked.txt").write_bytes(b"hidden modification\n")
            refuse(expect_status=False)
            self.assertEqual(entry.joinpath("tracked.txt").read_bytes(), b"hidden modification\n")
            entry.joinpath("tracked.txt").write_bytes(b"original\n")
            real_run(["git", "update-index", f"--no-{flag}", "tracked.txt"], cwd=entry, check=True)

        for field in ("clean", "process"):
            name = f"filter.fixture.{field}"
            real_run(["git", "config", name, "must-not-run-fixture-filter"], cwd=entry, check=True)
            refuse(expect_status=False)
            real_run(["git", "config", "--unset", name], cwd=entry, check=True)

        # An explicit gitlink in a standalone repository is not disposable
        # local state, even when this synthetic gitlink has no checkout.
        oid = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=entry, text=True).strip()
        real_run(["git", "update-index", "--add", "--cacheinfo", f"160000,{oid},synthetic-sub"],
                 cwd=entry, check=True)
        refuse(expect_status=False)
        real_run(["git", "update-index", "--force-remove", "synthetic-sub"], cwd=entry, check=True)

        # A clean primary repository may still own the common object/ref/index
        # store of another real linked checkout outside this pilot.
        other = root / "other-linked"
        real_run(["git", "worktree", "add", "--detach", str(other), "HEAD"],
                 cwd=entry, check=True, capture_output=True)
        refuse(expect_status=False)
        self.assertEqual(other.joinpath("tracked.txt").read_bytes(), b"original\n")

    def test_linked_prune_checks_actual_gitdir_and_never_deletes_after_failed_git_remove(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_linked_prune_refusal)

    def _exercise_linked_prune_refusal(self, root):
        pilot = root / "pilot"
        source = pilot / "source"
        entry = pilot / "wt-old-linked"
        self._init_prune_repo(source)
        # Make an uninitialized gitlink with a local commit ID; no real
        # submodule repository, URL, network operation or source download.
        oid = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
        subprocess.run(["git", "update-index", "--add", "--cacheinfo", f"160000,{oid},synthetic-sub"],
                       cwd=source, check=True)
        subprocess.run(["git", "commit", "-qm", "fixture gitlink"], cwd=source, check=True)
        subprocess.run(["git", "worktree", "add", "--detach", str(entry), "HEAD"],
                       cwd=source, check=True, capture_output=True)
        gitdir = Path(subprocess.check_output(
            ["git", "rev-parse", "--absolute-git-dir"], cwd=entry, text=True).strip()).resolve()
        common = source / ".git"
        lock = gitdir / "index.lock"
        lock.write_bytes(b"owned linked lock")
        real_run = subprocess.run

        def check(mode, *, apply):
            removals = []
            statuses = []

            def checked_run(argv, *args, **kwargs):
                env = kwargs["env"]
                self.assertEqual(env["GIT_CONFIG_GLOBAL"], os.devnull)
                self.assertNotIn("GIT_DIR", env)
                if "rev-parse" in argv and mode == "foreign-common":
                    outside = root.parent / "caller/.git"
                    return subprocess.CompletedProcess(argv, 0, f"{entry}\n{gitdir}\n{outside}\n", "")
                if "rev-parse" in argv and mode == "self-common":
                    nested = entry / "nested-owner/.git"
                    return subprocess.CompletedProcess(
                        argv, 0, f"{entry}\n{nested / 'worktrees/target'}\n{nested}\n", "")
                if "status" in argv:
                    statuses.append(argv)
                if "worktree" in argv and "remove" in argv:
                    removals.append(argv)
                    self.assertEqual(mode, "refused-remove")
                    self.assertIn(f"--git-dir={common}", argv)
                    self.assertEqual(argv[-1], str(entry))
                    return subprocess.CompletedProcess(argv, 1, "", "owned simulated refusal")
                return real_run(argv, *args, **kwargs)

            with (mock.patch.object(colab_bootstrap.subprocess, "run", side_effect=checked_run),
                  mock.patch.object(colab_bootstrap.shutil, "rmtree") as erase):
                report = colab_bootstrap.prune_stale_worktrees(pilot, min_age_hours=0, apply=apply)
            erase.assert_not_called()
            self.assertEqual(report["removed"], [])
            self.assertEqual(entry.joinpath("tracked.txt").read_bytes(), b"original\n")
            return report, removals, statuses

        report, removals, statuses = check("linked-lock", apply=True)
        self.assertEqual(report["candidates"], [])
        self.assertEqual(report["skipped_dirty"], ["wt-old-linked"])
        self.assertEqual((removals, statuses), ([], []))
        self.assertEqual(lock.read_bytes(), b"owned linked lock")
        lock.unlink()

        report, removals, statuses = check("foreign-common", apply=True)
        self.assertEqual(report["candidates"], [])
        self.assertEqual(report["skipped_dirty"], ["wt-old-linked"])
        self.assertEqual((removals, statuses), ([], []))

        nested = entry / "nested-owner/.git/worktrees/target"
        nested.mkdir(parents=True)
        nested.joinpath("gitdir").write_text(str(entry / ".git") + "\n", encoding="utf-8")
        report, removals, statuses = check("self-common", apply=True)
        self.assertEqual(report["candidates"], [])
        self.assertEqual(report["skipped_dirty"], ["wt-old-linked"])
        self.assertEqual((removals, statuses), ([], []))
        nested.joinpath("gitdir").unlink()
        for directory in (nested, nested.parent, nested.parent.parent, nested.parent.parent.parent):
            directory.rmdir()

        # Effective worktree-specific filter settings must also stop before
        # invoking the status refresh. The configured helper is never run.
        real_run(["git", "config", "extensions.worktreeConfig", "true"], cwd=source, check=True)
        real_run(["git", "config", "--worktree", "filter.fixture.clean", "must-not-run-fixture-filter"],
                 cwd=entry, check=True)
        report, removals, statuses = check("worktree-filter", apply=True)
        self.assertEqual(report["candidates"], [])
        self.assertEqual(report["skipped_dirty"], ["wt-old-linked"])
        self.assertEqual((removals, statuses), ([], []))
        real_run(["git", "config", "--worktree", "--unset", "filter.fixture.clean"], cwd=entry, check=True)

        sub = entry / "synthetic-sub"
        sub.mkdir(exist_ok=True)
        self.assertEqual(list(sub.iterdir()), [])
        witness = sub / "local-unverified"
        witness.write_bytes(b"preserve\n")
        report, removals, statuses = check("nonempty-gitlink", apply=True)
        self.assertEqual(report["candidates"], [])
        self.assertEqual(report["skipped_dirty"], ["wt-old-linked"])
        self.assertEqual((removals, statuses), ([], []))
        self.assertEqual(witness.read_bytes(), b"preserve\n")
        witness.unlink()

        report, removals, statuses = check("dry-clean", apply=False)
        self.assertEqual(report["candidates"], ["wt-old-linked"])
        self.assertEqual(report["skipped_dirty"], [])
        self.assertEqual((len(removals), len(statuses)), (0, 1))

        report, removals, statuses = check("refused-remove", apply=True)
        self.assertEqual(report["candidates"], ["wt-old-linked"])
        self.assertEqual(report["skipped_dirty"], ["wt-old-linked"])
        self.assertEqual((len(removals), len(statuses)), (1, 2))



if __name__ == "__main__":
    unittest.main()
