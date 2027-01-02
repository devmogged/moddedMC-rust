"""The original 1.0.0c visuals and audio travel with the release's own notices."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import zipfile


ROOT = Path(__file__).resolve().parent.parent
MOD = ROOT / "mods" / "saints-dragons"
# Byte-exact files from the mod's pinned 1.0.0c source 88e4539d52cf046d386e043022860328afe6f12a.
NOTICES = {
    "LICENSE": "e3d2e85bef942433f415b7e4fbc39092557fd6873ef27c84d8eaae22cdb3e2a6",
    "CREDIT": "91069f79e3e3ba122f349097a90b039c030f58db66f5c68c1932b27da687b84f",
}


class SaintsAssetNoticesTest(unittest.TestCase):
    def test_v100c_notice_bytes_match_the_pinned_source(self):
        for name, expected in NOTICES.items():
            with self.subTest(name=name):
                self.assertEqual(hashlib.sha256((MOD / f"{name}.md").read_bytes()).hexdigest(), expected)

    @unittest.skipUnless(shutil.which("pwsh"), "PowerShell required for archive staging")
    def test_archive_contains_exact_notices_and_rejects_a_missing_credit(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = dict(os.environ, SAINTS_FIXTURE=tmp, SAINTS_ROOT=str(MOD),
                       SAINTS_HELPER=str(ROOT / "scripts" / "saints-asset-notices.ps1"))
            cmd = [shutil.which("pwsh"), "-NoProfile", "-NonInteractive", "-Command", """
                $ErrorActionPreference = 'Stop'
                Add-Type -AssemblyName System.IO.Compression.FileSystem
                . $env:SAINTS_HELPER
                $z = [IO.Compression.ZipFile]::Open((Join-Path $env:SAINTS_FIXTURE 'out.zip'), 'Create')
                try { Add-SaintsAssetNotices $z $env:SAINTS_ROOT } finally { $z.Dispose() }
            """]
            subprocess.run(cmd, env=env, check=True, capture_output=True)
            archive = Path(tmp) / "out.zip"
            with zipfile.ZipFile(archive) as packed:
                self.assertCountEqual(packed.namelist(),
                                      [f"assets/saints-dragons/moddedmc/notices/{n.lower()}.txt" for n in NOTICES])
                for n in NOTICES:
                    self.assertEqual(packed.read(f"assets/saints-dragons/moddedmc/notices/{n.lower()}.txt"),
                                     (MOD / f"{n}.md").read_bytes())
            archive.unlink()
            shutil.copy2(MOD / "LICENSE.md", tmp)
            bad = subprocess.run(cmd, env=dict(env, SAINTS_ROOT=tmp), capture_output=True, text=True)
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn("CREDIT.md", bad.stderr)
