"""Pure Linux reference launcher admission controls; never starts Java, Xvfb or Openbox."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PWSH = shutil.which("pwsh")
DIST = "wrapper/dists/gradle-8.14.3-bin/cv11ve7ro1n3o1j4so8xd9n66"


@unittest.skipUnless(sys.platform == "linux" and PWSH, "requires PowerShell Core on Linux")
class ReferenceLinuxPlatform(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.scripts = self.root / "scripts"
        self.scripts.mkdir()
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.home = self.root / "home"
        self.home.mkdir()
        self.project = self.root / "reference-client-testkit"
        self.project.mkdir()
        for name in ("reference-client.ps1", "reference-client-linux.ps1", "legendary-reference.ps1"):
            shutil.copyfile(ROOT / "scripts" / name, self.scripts / name)
        # Exact reviewed wrapper metadata, authored as an inert fixture so the
        # ordinary sparse Scripts checkout needs no reference game project.
        (self.project / "gradle-wrapper.properties").write_text(
            "distributionBase=GRADLE_USER_HOME\n"
            "distributionPath=wrapper/dists\n"
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.14.3-bin.zip\n"
            "distributionSha256Sum=bd71102213493060956ec229d946beee57158dbd89d0e62b91bca0fa2c5f3531\n"
            "networkTimeout=10000\n"
            "validateDistributionUrl=true\n"
            "zipStoreBase=GRADLE_USER_HOME\n"
            "zipStorePath=wrapper/dists\n",
            encoding="utf-8",
        )
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": str(self.home),
            "LANG": "C.UTF-8",
            "NO_COLOR": "1",
            "REF_TEST_ROOT": str(self.root),
            "REF_TEST_CACHE": str(self.cache),
            "REF_TEST_PROJECT": str(self.project),
            "REF_TEST_HELPER": str(self.scripts / "reference-client-linux.ps1"),
        }

    def ps(self, args, **overrides):
        return subprocess.run(
            [PWSH, "-NoLogo", "-NoProfile", "-NonInteractive", *args],
            cwd=self.root, env={**self.env, **overrides},
            capture_output=True, text=True, timeout=20,
        )

    def helper(self, command, **overrides):
        return self.ps(
            ["-Command", "$ErrorActionPreference = 'Stop'; . $env:REF_TEST_HELPER; " + command],
            **overrides,
        )

    def refused(self, result, reason):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(reason, result.stderr)

    def test_unowned_and_direct_modes_refuse_before_any_run_directory(self):
        for script in ("reference-client.ps1", "legendary-reference.ps1"):
            for args, reason in (
                ([], "owning moddedmc-harness supervisor"),
                (["-BootstrapSmoke"], "direct reference preparation and bootstrap smoke"),
                (["-PrepareOnly"], "direct reference preparation and bootstrap smoke"),
            ):
                with self.subTest(script=script, args=args):
                    run = self.cache / "not-created"
                    result = self.ps(["-File", str(self.scripts / script), "-RunDir", str(run), *args])
                    self.refused(result, reason)
                    self.assertFalse(run.exists())

    def test_private_owner_metadata_only(self):
        authority = self.root / "synthetic-Xauthority"
        authority.write_bytes(b"test fixture only")
        authority.chmod(0o600)
        env = {
            "MODDEDMC_TESTKIT_OWNED_LINUX": "1",
            "MODDEDMC_TESTKIT_OWNED_XVFB": "1",
            "DISPLAY": ":123.0",
            "XAUTHORITY": str(authority),
        }
        # This calls only the metadata guard, never the actual Xlib probe.
        ok = self.helper("Assert-ReferenceLinuxOwner", **env)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.refused(
            self.helper("Assert-ReferenceLinuxOwner", **{**env, "MMC_CLIENT_SLOTS": "2"}),
            "single graphical slot",
        )
        self.refused(
            self.helper("Assert-ReferenceLinuxOwner", **{**env, "DISPLAY": "remote:123"}),
            "harness-owned authenticated Xvfb",
        )
        authority.chmod(0o644)
        self.refused(
            self.helper("Assert-ReferenceLinuxOwner", **env),
            "harness-owned authenticated Xvfb",
        )
        authority.chmod(0o600)
        alias = self.root / "authority-alias"
        alias.symlink_to(authority)
        self.refused(
            self.helper("Assert-ReferenceLinuxOwner", **{**env, "XAUTHORITY": str(alias)}),
            "linked or has the wrong file type",
        )

    def test_native_cache_and_jdk_path_selection_without_java(self):
        command = "Assert-ReferenceLinuxCachePath $env:REF_TEST_PATH $env:REF_TEST_CACHE $env:REF_TEST_ROOT"
        run = self.cache / "new-run"
        ok = self.helper(command, REF_TEST_PATH=str(run))
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertEqual(ok.stdout.strip(), str(run))
        self.assertFalse(run.exists())
        self.refused(
            self.helper(command, REF_TEST_PATH=str(self.root / "Cache" / "new-run")),
            "exact checkout cache",
        )
        alias = self.cache / "redirect"
        alias.symlink_to(self.home, target_is_directory=True)
        self.refused(
            self.helper(command, REF_TEST_PATH=str(alias / "new-run")),
            "contains a reparse point",
        )
        jdk = self.root / "jdk"
        (jdk / "bin").mkdir(parents=True)
        java = jdk / "bin/java"
        javac = jdk / "bin/javac"
        for path in (java, javac):
            path.write_bytes(b"synthetic, never executed")
            path.chmod(0o700)
        ok = self.helper("Get-ReferenceLinuxJava $env:REF_TEST_PATH", REF_TEST_PATH=str(java))
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertEqual(ok.stdout.strip(), str(java))
        javac.chmod(0o600)
        self.refused(
            self.helper("Get-ReferenceLinuxJava $env:REF_TEST_PATH", REF_TEST_PATH=str(java)),
            "executable native Java 21 JDK",
        )

    def test_offline_reference_wrapper_receipt_before_any_launch(self):
        gradle = self.cache / "isolated-gradle"
        (gradle / "caches").mkdir(parents=True)
        dist = gradle / DIST
        library = dist / "gradle-8.14.3/lib"
        library.mkdir(parents=True)
        marker = dist / "gradle-8.14.3-bin.zip.ok"
        marker.write_bytes(b"")
        (library / "gradle-launcher-8.14.3.jar").write_bytes(b"inert synthetic fixture")
        command = "ConvertTo-Json -Compress -InputObject @(Get-ReferenceOfflineGradleArgs $env:REF_TEST_PROJECT)"
        env = {"MMC_CLIENT_OFFLINE": "1", "GRADLE_USER_HOME": str(gradle)}
        result = self.helper(command, **env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), [
            "--gradle-user-home", str(gradle), "--offline",
            "-Dorg.gradle.java.installations.auto-download=false", "--no-daemon",
        ])
        self.refused(
            self.helper(command, **{**env, "MMC_CLIENT_OFFLINE": "0"}),
            "explicitly provisioned offline Gradle user",
        )
        self.refused(
            self.helper(command, **{**env, "GRADLE_OPTS": "synthetic"}),
            "ambient Java or Gradle overrides",
        )
        (gradle / "init.gradle").write_text("// test no execution", encoding="utf-8")
        self.refused(self.helper(command, **env), "Gradle initialization or home overrides")
        (gradle / "init.gradle").unlink()
        properties = self.project / "gradle-wrapper.properties"
        original = properties.read_bytes()
        properties.write_bytes(original.replace(b"8.14.3-bin.zip", b"8.14.2-bin.zip"))
        self.refused(self.helper(command, **env), "wrapper pin changed")
        properties.write_bytes(original + b" distributionUrl : https://example.invalid/other.zip\n")
        self.refused(self.helper(command, **env), "wrapper pin changed")
        # Same-length change to otherwise unselected metadata also refuses.
        properties.write_bytes(original.replace(b"10000", b"20000"))
        self.refused(self.helper(command, **env), "wrapper pin changed")
        properties.write_bytes(original)
        launcher = library / "gradle-launcher-8.14.3.jar"
        wrong = library / "gradle-launcher-8.14.2.jar"
        launcher.rename(wrong)
        self.refused(self.helper(command, **env), "exactly one expected Gradle launcher")
        wrong.unlink()
        self.refused(self.helper(command, **env), "exactly one expected Gradle launcher")
        launcher.write_bytes(b"inert synthetic fixture")
        wrong.write_bytes(b"inert extra launcher")
        self.refused(self.helper(command, **env), "exactly one expected Gradle launcher")
        wrong.unlink()
        self.assertEqual(self.helper(command, **env).returncode, 0)
        launcher.unlink()
        inert = self.root / "owned-inert-launcher"
        inert.write_bytes(b"never executed")
        launcher.symlink_to(inert)
        self.refused(self.helper(command, **env), "linked or has the wrong file type")
        launcher.unlink()
        launcher.write_bytes(b"inert synthetic fixture")
        self.assertEqual(self.helper(command, **env).returncode, 0)
        marker.unlink()
        self.assertNotEqual(self.helper(command, **env).returncode, 0)


if __name__ == "__main__":
    unittest.main()
