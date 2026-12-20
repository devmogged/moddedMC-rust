"""Run the existing stubbed shared-server fixture on hosted Linux only."""
import os
from pathlib import Path
import selectors
import shutil
import subprocess
import sys
import tempfile
import time
import unittest


OUTPUT_LIMIT = 32 * 1024
TIME_LIMIT = 45


def run_fixture(pwsh, fixture, scratch, env):
    """Keep a hung or noisy fixture from blocking or flooding Scripts."""
    deadline = time.monotonic() + TIME_LIMIT
    output = bytearray()
    with subprocess.Popen(
        [str(pwsh), "-NoProfile", "-NonInteractive", "-File", str(fixture)],
        cwd=scratch, env=env, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    ) as child:
        try:
            with selectors.DefaultSelector() as selection:
                selection.register(child.stdout, selectors.EVENT_READ)
                while True:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not selection.select(remaining):
                        raise TimeoutError("offline shared-server fixture exceeded 45 seconds")
                    count = min(4096, OUTPUT_LIMIT + 1 - len(output))
                    chunk = os.read(child.stdout.fileno(), count)
                    if not chunk:
                        break
                    output.extend(chunk)
                    if len(output) > OUTPUT_LIMIT:
                        raise ValueError("offline shared-server fixture exceeded 32 KiB of output")
            status = child.wait(timeout=max(0, deadline - time.monotonic()))
            return status, output.decode("utf-8", errors="replace")
        finally:
            if child.poll() is None:
                child.kill()


@unittest.skipUnless(sys.platform == "linux" and os.environ.get("GITHUB_ACTIONS") == "true",
                     "offline regression uses the hosted Linux Scripts runner")
class SharedServerFixtureTest(unittest.TestCase):
    def test_stubbed_publication_and_lease(self):
        # Resolve the runner-installed executable before stripping the child PATH.
        launcher = Path("/usr/bin/pwsh")
        self.assertTrue(launcher.is_file(), "hosted Scripts is missing /usr/bin/pwsh")
        pwsh = launcher.resolve(strict=True)
        self.assertTrue(pwsh.is_relative_to(Path("/opt/microsoft/powershell"))
                        or pwsh.is_relative_to(Path("/usr/bin")), "unexpected PowerShell installation")
        self.assertTrue(os.access(pwsh, os.X_OK), "hosted PowerShell is not executable")
        source = Path(__file__).resolve().parent
        with tempfile.TemporaryDirectory(prefix="shared-server-fixture-") as directory:
            scratch = Path(directory)
            scripts = scratch / "scripts"
            scripts.mkdir()
            empty_path = scratch / "no-native-tools"
            empty_path.mkdir()
            for name in ("shared-server.test.ps1", "shared-server.ps1"):
                original = source / name
                self.assertTrue(original.is_file() and not original.is_symlink(), name)
                shutil.copyfile(original, scripts / name)
            # No inherited runner credentials, git settings, or profile/cache paths.
            env = {
                "PATH": str(empty_path), "HOME": directory, "TMPDIR": directory,
                "DOTNET_CLI_TELEMETRY_OPTOUT": "1", "POWERSHELL_TELEMETRY_OPTOUT": "1",
                "POWERSHELL_UPDATECHECK": "Off",
            }
            code, output = run_fixture(pwsh, scripts / "shared-server.test.ps1", scratch, env)
            self.assertEqual(code, 0, output)
            self.assertIn("Shared server provenance checks passed", output)
            print("Shared server provenance checks passed (isolated offline fixture)")
