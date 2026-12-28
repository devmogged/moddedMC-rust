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


if __name__ == "__main__":
    unittest.main()
