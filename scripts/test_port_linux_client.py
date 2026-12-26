"""The stock and reference launchers share one Linux display boundary."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


@unittest.skipUnless(sys.platform == "linux" and shutil.which("pwsh"), "needs PowerShell on Linux")
class LinuxClientLauncher(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.scripts = self.root / "scripts"
        self.scripts.mkdir()
        for name in ("client", "client-graphics", "reference-client", "legendary-reference"):
            shutil.copy(Path(__file__).with_name(name + ".ps1"), self.scripts)
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.env = {k: v for k, v in os.environ.items()
                    if not k.startswith(("MODDEDMC_", "MMC_CLIENT_")) and k not in ("DISPLAY", "XAUTHORITY")}
        self.env["NO_COLOR"] = "1"

    def refused(self, script, run, reason, *args):
        result = subprocess.run(
            ["pwsh", "-NoProfile", "-NonInteractive", "-File", self.scripts / (script + ".ps1"),
             "-RunDir", run, *args], cwd=self.root, env=self.env,
            capture_output=True, text=True, timeout=20)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(reason, result.stderr)
        self.assertFalse(run.exists())

    def test_both_graphical_launchers_require_a_private_display(self):
        for launcher in ("client", "legendary-reference"):
            with self.subTest(launcher=launcher):
                run = self.cache / "run"
                self.env.pop("MODDEDMC_TESTKIT_OWNED_LINUX", None)
                self.refused(launcher, run, "owning moddedmc-harness supervisor")
                self.env["MODDEDMC_TESTKIT_OWNED_LINUX"] = "1"
                self.refused(launcher, run, "authenticated Xvfb display")

    def test_prepare_checks_the_release_before_creating_a_game_directory(self):
        oracle = self.cache / "harness-oracle/legendary-neoforge-1.21.1"
        (oracle / "mods").mkdir(parents=True)
        (oracle / "oracle.json").write_text(json.dumps({"minecraft": "1.21.1"}))
        (oracle / "mods/legendary_monsters-2.2.4 MC 1.21.1.jar").write_bytes(b"incorrect")
        self.refused("legendary-reference", self.cache / "run", "pinned oracle artifact", "-PrepareOnly")

    def test_prepare_rejects_sibling_paths_and_symlinks(self):
        self.refused("legendary-reference", self.root / "CACHE/run", "paths must be under", "-PrepareOnly")
        (self.cache / "link").symlink_to(self.root, target_is_directory=True)
        self.refused("legendary-reference", self.cache / "link/run", "reparse point", "-PrepareOnly")
