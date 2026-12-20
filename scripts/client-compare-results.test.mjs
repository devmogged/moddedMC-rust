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

function comparison(t, observations) {
  const root = mkdtempSync(join(tmpdir(), 'client-result-compare-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const scenario = join(root, 'semantic.txt');
  const lines = [
    'idmap ' + nativeId + ' ' + oracleId,
    ...observations.map(([subject]) =>
      'client assert_result ' + JSON.stringify({ pointer: '/value', equals: subject })),
  ];
  writeFileSync(scenario, lines.join('\n') + '\n');
  const reports = [];
  for (const [index, name] of ['subject', 'reference'].entries()) {
    const directory = join(root, name);
    const path = join(directory, 'report.json');
    mkdirSync(directory);
    const steps = observations.map((pair, i) =>
      ({ line: i + 2, step: lines[i + 1], status: 'PASS', result: pair[index] }));
    writeFileSync(path, JSON.stringify({ scenario, directory, status: 'PASS', steps, artifacts: [], metrics: {} }));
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
