import os
from pathlib import Path
import sys
import tempfile
import threading
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario
import port_trial


class TestFastScenario(unittest.TestCase):
    def test_line_stream_wakeup(self):
        stream = fast_scenario.LineStream()
        t0 = time.monotonic()
        th = threading.Thread(target=lambda: (time.sleep(0.03), stream.append("Started server; took 10ms")))
        th.start()
        n = stream.wait_for_update(0, timeout=2.0)
        th.join()
        self.assertEqual(n, 1)
        self.assertLess(time.monotonic() - t0, 0.5)

    def test_write_pumpkin_toml(self):
        with tempfile.TemporaryDirectory() as td:
            rd = Path(td)
            cfg = fast_scenario.write_pumpkin_toml(rd, 25565, seed="42", view_distance=6)
            self.assertIn('address = "127.0.0.1:25565"', cfg.read_text(encoding="utf-8"))
            fast_scenario.write_pumpkin_toml(rd, 31234, compression=True)
            updated = cfg.read_text(encoding="utf-8")
            self.assertIn('address = "127.0.0.1:31234"', updated)
            self.assertIn("enabled = true", updated)

    def test_port_pair_allocation_and_release(self):
        p = fast_scenario.find_free_port_pair()
        self.assertGreater(p, 1024)
        fast_scenario.release_port_pair(p)

    def test_mock_server_scenario(self):
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            mock_srv = td_path / "mock_server.py"
            mock_srv.write_text(
                "#!/usr/bin/env python3\nimport sys\nprint('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    c = line.strip()\n"
                "    if c == 'ping': print('PONG_OK', flush=True)\n    elif c == 'stop': break\n",
                encoding="utf-8",
            )
            os.chmod(mock_srv, 0o755)
            scen = td_path / "sample.txt"
            scen.write_text("start\nawait-cmd 3 PONG_OK && ping\nreject BAD\nstop\n", encoding="utf-8")
            res = fast_scenario.run_scenario(scen, server_exe=mock_srv, bot_exe=mock_srv, quiet=True)
            self.assertTrue(res.passed, f"Unexpected failures: {res.failures}")


    def test_port_trial_fast_translation(self):
        cmd = port_trial._translate_fast_cmd(
            "pack-mod.ps1", ["-Crate", "refinedstorage", "-OutDir", "/tmp/out", "-NoBuild"], {}
        )
        self.assertIsNotNone(cmd)
        self.assertIn("--crate", cmd)
        self.assertIn("--no-build", cmd)
        self.assertIsNone(port_trial._translate_fast_cmd("pack-mod.ps1", ["-Crate", "x"], {"MMC_PORT_USE_PWSH": "1"}))
        scmd = port_trial._translate_fast_cmd(
            "scenario.ps1", ["-Scenario", "a.txt", "-Port", "25565", "-RunDir", "run/x", "-NoCache", "-FailFast"], {}
        )
        self.assertIsNotNone(scmd)
        self.assertIn("--port", scmd)
        self.assertIn("--run-dir", scmd)
        self.assertEqual(scmd[-1], "a.txt")


if __name__ == "__main__":
    unittest.main()
