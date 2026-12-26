import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const source = fileURLToPath(new URL('./fresh-install-test.ps1', import.meta.url));
const harness = String.raw`
param([string] $Source, [string] $Fixture, [string] $Mode)
$ErrorActionPreference = 'Stop'
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile(
    $Source, [ref] $tokens, [ref] $errors)
if ($errors.Count) { throw 'Invalid fresh install script' }
$outer = $ast.EndBlock.Statements | Where-Object {
    $_ -is [System.Management.Automation.Language.TryStatementAst] -and $_.Finally
}
if (@($outer).Count -ne 1) { throw 'Expected one top-level cleanup block' }
$check = $outer.Finally.Find({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'Check' -and $node.CommandElements.Count -gt 1 -and
        $node.CommandElements[1].Value -ceq 'Uninstaller runs silently'
}, $true)
if (-not $check) { throw 'Could not isolate the uninstaller check' }
$statement = $check
while ($statement.Parent -and -not [object]::ReferenceEquals($statement.Parent, $outer.Finally)) {
    $statement = $statement.Parent
}
if (-not [object]::ReferenceEquals($statement.Parent, $outer.Finally)) {
    throw 'Uninstaller check is not in cleanup'
}

# Fail closed if the selected source gains any operation the fixture does not model.
$allowed = @('Check', 'Test-Path', 'Start-Process', 'Wait-Until')
$commands = $statement.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst]
}, $true)
foreach ($command in $commands) {
    if ($command.GetCommandName() -cnotin $allowed -or
            $command.InvocationOperator -ne [System.Management.Automation.Language.TokenKind]::Unknown) {
        throw 'Unexpected uninstaller fixture code: command is not an allowed literal invocation'
    }
}
$unmodeled = $statement.Find({
    param($node)
    $node -is [System.Management.Automation.Language.InvokeMemberExpressionAst] -or
        $node -is [System.Management.Automation.Language.RedirectionAst] -or
        $node -is [System.Management.Automation.Language.UsingExpressionAst]
}, $true)
if ($unmodeled) { throw 'Unexpected uninstaller fixture code: unmodeled operation' }

$root = $Fixture
$app = Join-Path $root 'app'
$appExecutable = Join-Path $app 'moddedMC.exe'
New-Item -ItemType Directory -Path $app | Out-Null
[IO.File]::WriteAllText($appExecutable, 'placeholder app, never run')
if ($Mode -ne 'missing') {
    [IO.File]::WriteAllText((Join-Path $app 'uninstall.exe'), 'placeholder uninstaller, never run')
}

$results = [Collections.Generic.List[object]]::new()
$script:launches = 0
$installAttempted = $Mode -ne 'not-attempted'
function Check($name, [scriptblock] $test, [switch] $NonBlocking) {
    try { $detail = & $test; $results.Add([pscustomobject]@{check=$name; result='PASS'; detail="$detail"}) }
    catch { $results.Add([pscustomobject]@{check=$name; result='FAIL'; detail=$_.Exception.Message}) }
}
function Start-Process([string] $FilePath, [string] $WorkingDirectory, [string[]] $ArgumentList, [switch] $PassThru, [switch] $Wait) {
    if (-not $PassThru -or -not $Wait -or (Resolve-Path -LiteralPath $WorkingDirectory).Path -ne (Resolve-Path -LiteralPath $app).Path -or ($ArgumentList -join ' ') -ne '/S' -or
            -not (Test-Path -LiteralPath $FilePath -PathType Leaf)) { throw 'bad stub invocation' }
    $script:launches += 1
    if ($Mode -ne 'lingering') { Remove-Item -LiteralPath $appExecutable }
    $exitCode = if ($Mode -eq 'nonzero') { 7 } else { 0 }
    [pscustomobject]@{ ExitCode = $exitCode }
}
function Wait-Until([scriptblock] $condition, [int] $seconds, [string] $what) {
    if (-not (& $condition)) { throw "timed out waiting for $what" }
}
function Invoke-RestMethod { throw 'offline uninstaller fixture refuses network' }

# Execute only the isolated check or its old guard, never the full finally block.
& ([ScriptBlock]::Create($statement.Extent.Text))
[ordered]@{ checks = $results.ToArray(); attempted = $script:launches; appExists = Test-Path $appExecutable } |
    ConvertTo-Json -Depth 4 -Compress
`;

function run(t, mode, probe) {
  const folder = mkdtempSync(join(tmpdir(), 'fresh-install-check-'));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const script = join(folder, 'fixture.ps1');
  writeFileSync(script, harness);
  let inspected = source;
  if (probe) {
    const original = readFileSync(source, 'utf8');
    const anchor = "Check 'Uninstaller runs silently' {";
    assert.ok(original.includes(anchor));
    inspected = join(folder, 'probe.ps1');
    writeFileSync(inspected, original.replace(anchor, () => anchor + '\n        ' + probe));
  }
  const result = spawnSync('pwsh', ['-NoLogo', '-NoProfile', '-NonInteractive', '-File',
    script, inspected, folder, mode], {
    encoding: 'utf8', timeout: 20_000,
    env: { ...process.env, HOME: folder, USERPROFILE: folder,
      POWERSHELL_TELEMETRY_OPTOUT: '1', DOTNET_CLI_TELEMETRY_OPTOUT: '1' },
  });
  assert.ifError(result.error);
  if (probe) {
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Unexpected uninstaller fixture code/);
    assert.doesNotMatch(result.stdout, /attempted/);
    return;
  }
  assert.equal(result.status, 0, result.stderr);
  return JSON.parse(result.stdout);
}

test('fresh install smoke passes when uninstall exits zero and removes the app', t => {
  const report = run(t, 'success');
  assert.equal(report.attempted, 1);
  assert.equal(report.appExists, false);
  assert.deepEqual(report.checks, [{ check: 'Uninstaller runs silently', result: 'PASS', detail: 'exit code 0' }]);
});

test('fresh install smoke still fails when a zero-exit uninstall leaves the app', t => {
  const report = run(t, 'lingering');
  assert.equal(report.attempted, 1);
  assert.equal(report.appExists, true);
  assert.equal(report.checks.length, 1);
  assert.equal(report.checks[0].result, 'FAIL');
  assert.match(report.checks[0].detail, /waiting for files to go/);
});

test('fresh install smoke reports a missing uninstaller instead of silently skipping it', t => {
  const report = run(t, 'missing');
  assert.equal(report.attempted, 0);
  assert.equal(report.checks.length, 1, 'missing uninstaller must produce a check result');
  assert.equal(report.checks[0].result, 'FAIL');
  assert.match(report.checks[0].detail, /uninstall\.exe not installed/);
});

test('fresh install smoke never launches an uninstaller before an install was attempted', t => {
  const report = run(t, 'not-attempted');
  assert.equal(report.attempted, 0);
  assert.equal(report.appExists, true);
  assert.deepEqual(report.checks, []);
});

test('fresh install smoke fails a nonzero uninstall even if the app disappeared', t => {
  const report = run(t, 'nonzero');
  assert.equal(report.attempted, 1);
  assert.equal(report.appExists, false);
  assert.equal(report.checks.length, 1);
  assert.equal(report.checks[0].result, 'FAIL', 'removing the app cannot excuse a nonzero exit');
  assert.match(report.checks[0].detail, /exit code 7/);
});

for (const [name, probe] of [
  ['unexpected command', "Write-Output 'unused probe'"],
  ['dynamic command', "& ('Write' + '-Output') 'unused probe'"],
  ['direct method call', '[Math]::Abs(-1)'],
]) {
  test('fresh install smoke fixture blocks ' + name + ' before running the check', t => {
    run(t, 'success', probe);
  });
}
