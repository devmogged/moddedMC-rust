import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const compare = fileURLToPath(new URL('./client-compare.ps1', import.meta.url));
const nativeId = 'create:moddedmc/display/shaft/2';
const oracleId = 'create:block/shaft';
const fixture = String.raw`
param($Compare, $Scenario, $Subject, $Reference)
$ErrorActionPreference = 'Stop'
# The compare command's report-only mode must not try to launch or render Minecraft.
# Use a throwing image helper so even an accidental screenshot comparison fails.
Add-Type -TypeDefinition @'
namespace ModdedMc {
    public sealed class ClientImageDiff {
        public static void Compare(string a, string b, string c, int tolerance) {
            throw new System.InvalidOperationException("No images in a semantic fixture");
        }
    }
}
'@
& $Compare -Scenario $Scenario -SubjectReport $Subject -ReferenceReport $Reference
exit $LASTEXITCODE
`;

function runComparison(t, lines, sideReport) {
  const root = mkdtempSync(join(tmpdir(), 'client-result-compare-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const scenario = join(root, 'semantic.txt');
  writeFileSync(scenario, lines.join('\n') + '\n');
  const reports = [];
  for (const [index, name] of ['subject', 'reference'].entries()) {
    const directory = join(root, name);
    const path = join(directory, 'report.json');
    mkdirSync(directory);
    const { status = 'PASS', steps } = sideReport(index);
    writeFileSync(path, JSON.stringify({ scenario, directory, status, steps, artifacts: [], metrics: {} }));
    reports.push(path);
  }
  const script = join(root, 'fixture.ps1');
  writeFileSync(script, fixture);
  const run = spawnSync('pwsh', ['-NoLogo', '-NoProfile', '-NonInteractive', '-File',
    script, compare, scenario, ...reports], {
    encoding: 'utf8', timeout: 30_000,
    env: { ...process.env, HOME: root, USERPROFILE: root,
      DOTNET_CLI_TELEMETRY_OPTOUT: '1', POWERSHELL_TELEMETRY_OPTOUT: '1' },
  });
  assert.ifError(run.error);
  assert.equal(run.status, 1, run.stderr);
  const report = JSON.parse(readFileSync(join(root, 'subject', 'differential', 'comparison.json'), 'utf8'));
  assert.equal(report.status, 'FAIL');
  assert.ok(report.errors.includes('No paired screenshots'));
  assert.deepEqual(report.frames, []);
  return report;
}

function comparison(t, observations) {
  const lines = [
    'idmap ' + nativeId + ' ' + oracleId,
    ...observations.map(([subject]) =>
      'client assert_result ' + JSON.stringify({ pointer: '/value', equals: subject })),
  ];
  const report = runComparison(t, lines, index => ({
    steps: observations.map((pair, i) =>
      ({ line: i + 2, step: lines[i + 1], status: 'PASS', result: pair[index] })),
  }));
  return report.comparisons.map(observation => [observation.command, observation.match]);
}

test('client comparison keeps scalar idmap behaviors without rendering', t => {
  assert.deepEqual(comparison(t, [
    [nativeId, oracleId],
    [nativeId, 'create:block/flywheel'],
    ['minecraft:stone', 'minecraft:stone'],
  ]), [['assert_result', true], ['assert_result', false], ['assert_result', true]]);
});

test('client comparison normalizes nested report values without mapping property names or reordering arrays', t => {
  assert.deepEqual(comparison(t, [
    [{ slots: [[{ item: nativeId }]], extra: [null, 1, true, []] },
      { slots: [[{ item: oracleId }]], extra: [null, 1, true, []] }],
    [{ [nativeId]: nativeId }, { [oracleId]: oracleId }],
    [[nativeId, 'minecraft:stone'], ['minecraft:stone', oracleId]],
    [{ item: nativeId }, { item: 'create:block/unknown' }],
    [{ item: nativeId }, { item: oracleId.toUpperCase() }],
    [{ item: oracleId }, { item: nativeId }],
  ]), [['assert_result', true], ['assert_result', false], ['assert_result', false],
    ['assert_result', false], ['assert_result', false], ['assert_result', false]]);
});

test('client comparison does not flatten a singleton result array into a scalar', t => {
  assert.deepEqual(comparison(t, [
    [['minecraft:stone'], 'minecraft:stone'],
    ['minecraft:stone', ['minecraft:stone']],
    [[], null],
    [[nativeId], [oracleId]],
    [[], []],
    [null, null],
  ]), [['assert_result', false], ['assert_result', false], ['assert_result', false],
    ['assert_result', true], ['assert_result', true], ['assert_result', true]]);
});

const coverageError = 'Reports do not cover every executable scenario line exactly once';

function peerComparison(t, alter = steps => ({ steps })) {
  // These commands and observed row shapes mirror tests/client/harness-peer.txt
  // and the native harness's Join/Bot results. This fixture only compares JSON.
  const lines = [
    'seed 12345',
    'area -5 149 -5 5 155 5',
    'start',
    'client join',
    'bot join Peer',
    'cmd item replace entity Peer hotbar.0 with minecraft:diamond_block',
    'bot Peer expect slot 36 minecraft:diamond_block 1',
    'client assert_model {"pos":[2,151,2],"expected":"minecraft:block/diamond_block"}',
    'stop',
  ];
  const results = [null, null, { peer: 'Peer' }, null,
    { peer: 'Peer', action: 'expect slot 36 minecraft:diamond_block 1' },
    { model: 'minecraft:block/diamond_block', missing: false }, null];
  return runComparison(t, lines, side => alter(results.map((result, index) => ({
    line: index + 3, step: lines[index + 2], status: 'PASS', result,
  })), side));
}

test('owned Pulse stream predicate is tied to the selected sink and game JVM', () => {
  const launcher = fileURLToPath(new URL('./client.ps1', import.meta.url));
  const source = launcher.replaceAll("'", "''");
  const command = "$source='" + source + "'\n" + String.raw`
$ErrorActionPreference = 'Stop'
$tokens = $null
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($source, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count) { throw 'Invalid launcher syntax.' }
$function = $ast.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Test-StockPulseInput' }, $true)
if ($null -eq $function) { throw 'Missing actual Pulse stream predicate.' }
. ([scriptblock]::Create($function.Extent.Text))
$stream = @{index=1; sink=0; driver='protocol-native.c'; mute=$false; corked=$false;
    properties=@{'application.process.binary'='java'; 'application.process.id'='123'};
    volume=@{'front-left'=@{value=65536}; 'front-right'=@{value=65536}}}
if (-not (Test-StockPulseInput $stream 0 123)) { throw 'Actual-style stream was refused.' }
if (Test-StockPulseInput $stream 1 123) { throw 'Wrong sink accepted.' }
if (Test-StockPulseInput $stream 0 124) { throw 'Wrong JVM accepted.' }
$stream.mute = $true
if (Test-StockPulseInput $stream 0 123) { throw 'Muted stream accepted.' }
$stream.mute = $false
$stream.corked = $true
if (Test-StockPulseInput $stream 0 123) { throw 'Corked stream accepted.' }
$stream.corked = $false
$stream.volume['front-left'].value = 0
if (Test-StockPulseInput $stream 0 123) { throw 'Zero volume accepted.' }
$stream.volume['front-left'].value = 65536
$stream.driver = 'foreign'
if (Test-StockPulseInput $stream 0 123) { throw 'Foreign driver accepted.' }
# Execute only the exact existing Openbox resolver assignment, never a window.
$assignments = @($ast.FindAll({ param($node)
    $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
    $node.Left.Extent.Text -ceq '$openbox' -and $node.Right.Extent.Text.StartsWith('Get-Command openbox')
}, $true))
if ($assignments.Count -ne 1) { throw 'Expected one actual scalar Openbox resolver.' }
$resolve = [scriptblock]::Create($assignments[0].Extent.Text)
$dir = [IO.Directory]::CreateTempSubdirectory('mmc-resolver-test-').FullName
$previousPath = $env:PATH
try {
    $one = [IO.Directory]::CreateDirectory((Join-Path $dir 'first')).FullName
    $two = [IO.Directory]::CreateDirectory((Join-Path $dir 'second')).FullName
    $file = if ($IsWindows) { 'openbox.exe' } else { 'openbox' }
    $first = Join-Path $one $file
    $second = Join-Path $two $file
    foreach ($path in @($first, $second)) {
        [IO.File]::WriteAllText($path, 'not executed')
        if (-not $IsWindows) {
            [IO.File]::SetUnixFileMode($path, [IO.UnixFileMode]::UserRead -bor [IO.UnixFileMode]::UserExecute)
        }
    }
    $env:PATH = $one + [IO.Path]::PathSeparator + $two
    . $resolve
    if ($openbox -isnot [string] -or $openbox -cne $first) { throw 'Expected first scalar application.' }
    $env:PATH = $two + [IO.Path]::PathSeparator + $one
    . $resolve
    if ($openbox -isnot [string] -or $openbox -cne $second) { throw 'Expected changed PATH precedence.' }
} finally {
    $env:PATH = $previousPath
    [IO.Directory]::Delete($dir, $true)
}
`;
  const result = spawnSync('pwsh', ['-NoProfile', '-NonInteractive', '-EncodedCommand',
    Buffer.from(command, 'utf16le').toString('base64')], { encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr);
});

test('client comparison counts successful peer joins and actions as executable lines', t => {
  const report = peerComparison(t);
  assert.deepEqual(report.errors, ['No paired screenshots']);
  assert.deepEqual(report.comparisons.map(({ command, match }) => [command, match]),
    [['join', true], ['assert_model', true]]);
});

test('client comparison rejects missing or duplicate peer lines even when both reports agree', t => {
  const omitted = peerComparison(t, steps => ({
    steps: steps.filter(step => step.line !== 5 && step.line !== 7),
  }));
  assert.ok(omitted.errors.includes(coverageError));
  const duplicated = peerComparison(t, steps => ({
    steps: [...steps.slice(0, 5), steps[4], ...steps.slice(5)],
  }));
  assert.ok(duplicated.errors.includes(coverageError));
});

test('client comparison still rejects a failed peer action without mistaking it for a missing line', t => {
  const report = peerComparison(t, (steps, side) => {
    if (side === 0) return { steps };
    for (const step of steps) {
      if (step.line === 7) { step.status = 'FAIL'; step.result = null; }
      if (step.line > 7) { step.status = 'NOT_RUN'; step.result = null; }
    }
    return { steps, status: 'FAIL' };
  });
  assert.ok(!report.errors.includes(coverageError));
  assert.ok(report.errors.includes('Step 7: subject=PASS, reference=FAIL'));
  assert.ok(report.errors.includes('Run statuses: subject=PASS, reference=FAIL'));
});
