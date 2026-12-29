"""Platform selection for the worker report, without running its live preflight."""
import base64
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SOURCE = Path(__file__).with_name("preflight.ps1")
POWERSHELL = shutil.which("pwsh")
PROBE = r"""
$ErrorActionPreference = 'Stop'
$tokens = $null
$errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile(
    $env:MMC_WORKER_PREFLIGHT_FIXTURE_SOURCE, [ref]$tokens, [ref]$errors)
function Assert-That([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}
Assert-That ($errors.Count -eq 0) 'worker preflight source did not parse'
# Import only the exact pure/owned helper definitions, never the full worker script.
foreach ($name in @('Get-WorkerPreflightJava', 'Get-WorkerPreflightSlotBusy')) {
    $defs = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.FunctionDefinitionAst]
    }, $true) | Where-Object { $_.Name -ceq $name })
    Assert-That ($defs.Count -eq 1) "expected unique helper $name"
    . ([scriptblock]::Create($defs[0].Extent.Text))
}

$root = $env:MMC_WORKER_PREFLIGHT_FIXTURE_ROOT
$repo = Join-Path $root 'owned repo'
$explicitHome = Join-Path $root 'owned JAVA_HOME'
$cached = Join-Path $repo 'cache\jdk-25.0.5+8'
[void][IO.Directory]::CreateDirectory((Join-Path $cached 'bin'))
[void][IO.Directory]::CreateDirectory((Join-Path $explicitHome 'bin'))
$cachedLinux = Join-Path $cached 'bin/java'
$cachedWindows = Join-Path $cached 'bin\java.exe'
$explicitLinux = Join-Path $explicitHome 'bin/java'
$explicitWindows = Join-Path $explicitHome 'bin\java.exe'
# These are only synthetic regular files. Nothing is executed.
[IO.File]::WriteAllText($cachedLinux, 'cached linux sentinel')
[IO.File]::WriteAllText($explicitLinux, 'explicit linux sentinel')
[IO.File]::WriteAllText($explicitWindows, 'explicit windows sentinel')
$linux = Get-WorkerPreflightJava $repo $explicitHome $true
$windows = Get-WorkerPreflightJava $repo $explicitHome $false
Assert-That ($linux.Home -ceq $cached -and $linux.Executable -ceq $cachedLinux) 'Linux cached JDK not selected'
Assert-That ($windows.Home -ceq $explicitHome -and $windows.Executable -ceq $explicitWindows) 'Windows must not select bin/java'
[IO.File]::Delete($cachedLinux)
[IO.File]::WriteAllText($cachedWindows, 'cached windows sentinel')
$linux = Get-WorkerPreflightJava $repo $explicitHome $true
$windows = Get-WorkerPreflightJava $repo $explicitHome $false
Assert-That ($linux.Home -ceq $explicitHome -and $linux.Executable -ceq $explicitLinux) 'Linux must not select bin/java.exe'
Assert-That ($windows.Home -ceq $cached -and $windows.Executable -ceq $cachedWindows) 'Windows cached JDK not selected'
[IO.File]::Delete($cachedWindows)
[IO.File]::Delete($explicitLinux)
[IO.File]::Delete($explicitWindows)
foreach ($linuxCase in @($true, $false)) {
    $missing = Get-WorkerPreflightJava $repo $explicitHome $linuxCase
    Assert-That ($missing.Home -ceq $explicitHome -and $null -eq $missing.Executable) 'missing explicit JDK must not qualify'
}

# Linux deliberately refuses to infer an actual shared slot. A null PUBLIC
# would have failed the old Join-Path, under this test's Stop policy.
Assert-That ($null -eq (Get-WorkerPreflightSlotBusy $true $null)) 'Linux slot report must remain unknown'
$ownedPublic = Join-Path $root 'owned windows public'
[void][IO.Directory]::CreateDirectory($ownedPublic)
$ownedSlot = Join-Path $ownedPublic 'moddedmc-harness-client-slot.lock'
Assert-That (-not (Get-WorkerPreflightSlotBusy $false $ownedPublic)) 'absent Windows fixture slot must be free'
Assert-That (-not (Test-Path -LiteralPath $ownedSlot)) 'report created a synthetic slot'
[IO.File]::WriteAllText($ownedSlot, 'owned slot sentinel')
Assert-That (-not (Get-WorkerPreflightSlotBusy $false $ownedPublic)) 'normal owned Windows fixture slot must be free'
Assert-That ([IO.File]::ReadAllText($ownedSlot) -ceq 'owned slot sentinel') 'report changed synthetic slot bytes'

# Run only the exact new Linux client-status policy with stubbed inputs.
$guards = @($ast.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.IfStatementAst] -and
        $node.Extent.Text.StartsWith('if ($Client -and $linux) {')
}, $true))
Assert-That ($guards.Count -eq 1) 'expected unique Linux graphical readiness blocker'
$guard = [scriptblock]::Create($guards[0].Extent.Text)
$blockers = [System.Collections.Generic.List[string]]::new()
function Block([string]$Problem, [string]$Fix) { $blockers.Add("$Problem -> $Fix") }
$Client = $true; $linux = $true
. $guard
Assert-That ($blockers.Count -eq 1 -and $blockers[0].StartsWith('Linux graphical readiness is not checked by this report')) 'Linux client status must not report READY'
$blockers.Clear()
$Client = $false; $linux = $true
. $guard
Assert-That ($blockers.Count -eq 0) 'Linux build-only reporting gained a client blocker'
$Client = $true; $linux = $false
. $guard
Assert-That ($blockers.Count -eq 0) 'Windows reporting gained a Linux blocker'
Write-Output 'worker preflight synthetic platform checks passed'
"""


@unittest.skipUnless(POWERSHELL, "worker preflight platform checks require pwsh")
class WorkerPreflightPlatformTests(unittest.TestCase):
    def test_native_java_selection_and_unchecked_linux_slot(self):
        # The command uses an encoded literal script and disposable paths. It
        # never dot-sources preflight.ps1 or invokes Java, Git or a real slot.
        source = SOURCE.read_text(encoding="utf-8")
        self.assertEqual(source.count("$javaSelection = Get-WorkerPreflightJava $repo $env:JAVA_HOME $linux"), 1)
        self.assertEqual(source.count("& ($javaSelection.Executable) -version"), 1)
        self.assertEqual(source.count("$slotBusy = Get-WorkerPreflightSlotBusy $linux $env:PUBLIC"), 1)
        self.assertIn("slot_busy = $slotBusy", source)
        self.assertIn("if ($null -eq $slotBusy) { 'not checked' }", source)
        self.assertIn("status = if ($blockers.Count) { 'BLOCKED' } else { 'READY' }", source)
        self.assertIn("if ($blockers.Count) { exit 2 }", source)

        with tempfile.TemporaryDirectory() as root:
            env = dict(os.environ, MMC_WORKER_PREFLIGHT_FIXTURE_SOURCE=str(SOURCE),
                       MMC_WORKER_PREFLIGHT_FIXTURE_ROOT=root)
            encoded = base64.b64encode(PROBE.encode("utf-16le")).decode("ascii")
            result = subprocess.run(
                [POWERSHELL, "-NoProfile", "-NonInteractive", "-EncodedCommand", encoded],
                env=env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("worker preflight synthetic platform checks passed", result.stdout)


if __name__ == "__main__":
    unittest.main()
