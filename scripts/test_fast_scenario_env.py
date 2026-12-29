import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import fast_scenario as fs


class FastScenarioWorkerPoolDefaultsTests(unittest.TestCase):
    def _capture_spawn_env(self, base_env: dict[str, str]) -> dict[str, str]:
        captured: dict[str, str] = {}

        def fake_popen(cmd, **kwargs):
            captured.update(kwargs.get("env") or {})
            raise RuntimeError("stop-after-capture")

        with tempfile.TemporaryDirectory() as tmp:
            sc = Path(tmp) / "t.txt"
            sc.write_text("start\nstop\n", encoding="utf-8")
            with mock.patch.dict(os.environ, base_env, clear=True), \
                 mock.patch.object(fs.subprocess, "Popen", side_effect=fake_popen):
                fs.run_scenario(
                    sc,
                    server_exe=Path(tmp) / "pack-dev",
                    bot_exe=Path(tmp) / "moddedmc-bot",
                    no_cache=True,
                )
        return captured

    def test_sets_default_rayon_and_tokio_thread_bounds_when_unset(self):
        env = self._capture_spawn_env({
            "PATH": os.environ.get("PATH", ""),
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1",
            "MODDEDMC_ASSET_JARS": os.pathsep,
        })
        self.assertEqual(env.get("RAYON_NUM_THREADS"), "2")
        self.assertEqual(env.get("TOKIO_WORKER_THREADS"), "2")

    def test_respects_explicit_caller_thread_overrides(self):
        env = self._capture_spawn_env({
            "PATH": os.environ.get("PATH", ""),
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1",
            "MODDEDMC_ASSET_JARS": os.pathsep,
            "RAYON_NUM_THREADS": "6",
            "TOKIO_WORKER_THREADS": "4",
        })
        self.assertEqual(env.get("RAYON_NUM_THREADS"), "6")
        self.assertEqual(env.get("TOKIO_WORKER_THREADS"), "4")


if __name__ == "__main__":
    unittest.main()
