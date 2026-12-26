import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { buildPerfGateReceipt, comparePackets, evaluateGate, formatMarkdown, median } from './perf-gate.mjs';

function makeSummary(overrides = {}) {
  const base = {
    inputs: { mods: [] },
    boots: [{ event: 'ready', seconds: 1.5 }],
    loaded_mod_counts: [],
    peak_rss_bytes: 200 * 1024 * 1024,
    windows: [
      {
        window: 1,
        seconds: 25,
        cpu_seconds: 10.0,
        steady_rss_bytes: 180 * 1024 * 1024,
      },
    ],
    tick_windows: [
      { window: 1, ticks: 100, mean_ms: 10.0, p50_ms: 9.5, p95_ms: 12.0, p99_ms: 15.0, max_ms: 18.0 },
      { window: 1, ticks: 100, mean_ms: 10.0, p50_ms: 9.5, p95_ms: 12.0, p99_ms: 15.0, max_ms: 18.0 },
    ],
    traffic: [{ name: 'observer', bytes_per_minute: 500 * 1024 }],
    storage: { bytes: 2048 * 1024 },
  };
  return { ...base, ...overrides };
}

test('median handles odd and even collections', () => {
  assert.equal(median([30, 10, 20]), 20);
  assert.equal(median([40, 10, 30, 20]), 25);
  assert.equal(median([]), null);
});

test('passes when every metric stays within +5% threshold', () => {
  const base = [makeSummary(), makeSummary()];
  const head = [
    makeSummary({
      peak_rss_bytes: Math.round(200 * 1024 * 1024 * 1.049),
      windows: [{ window: 1, seconds: 25, cpu_seconds: 10.49, steady_rss_bytes: Math.round(180 * 1024 * 1024 * 1.049) }],
      tick_windows: [{ window: 1, ticks: 100, mean_ms: 10.49, p99_ms: 15.74 }],
      traffic: [{ name: 'observer', bytes_per_minute: 500 * 1024 * 1.049 }],
      storage: { bytes: Math.round(2048 * 1024 * 1.049) },
    }),
  ];
  const report = evaluateGate(base, head);
  assert.equal(report.ok, true);
  assert.equal(report.regressions.length, 0);
  assert.match(formatMarkdown(report), /Result: \*\*PASS\*\*/);
});

test('fails when any single metric regresses over its limit', () => {
  const cases = [
    ['tick_mean_ms', { tick_windows: [{ window: 1, ticks: 100, mean_ms: 10.51, p99_ms: 15.0 }] }],
    ['tick_p99_ms', { tick_windows: [{ window: 1, ticks: 100, mean_ms: 10.0, p99_ms: 17.26 }] }],
    ['cpu_seconds', { windows: [{ window: 1, seconds: 25, cpu_seconds: 10.51, steady_rss_bytes: 180 * 1024 * 1024 }] }],
    ['steady_rss_mb', { windows: [{ window: 1, seconds: 25, cpu_seconds: 10.0, steady_rss_bytes: Math.round(180 * 1024 * 1024 * 1.051) }] }],
    ['peak_rss_mb', { peak_rss_bytes: Math.round(200 * 1024 * 1024 * 1.051) }],
    ['wire_kib_per_min', { traffic: [{ name: 'observer', bytes_per_minute: 500 * 1024 * 1.051 }] }],
    ['storage_kib', { storage: { bytes: Math.round(2048 * 1024 * 1.051) } }],
  ];
  for (const [metricKey, override] of cases) {
    const report = evaluateGate([makeSummary()], [makeSummary(override)]);
    assert.equal(report.ok, false, `expected failure for ${metricKey}`);
    assert.deepEqual(report.regressions.map(r => r.key), [metricKey]);
  }
});

test('tick p99 tolerates its measured runner noise', () => {
  const report = evaluateGate([makeSummary()], [makeSummary({ tick_windows: [{ window: 1, ticks: 100, mean_ms: 10.0, p99_ms: 16.4 }] })]);
  assert.equal(report.ok, true);
});

test('median across repeated runs ignores one transient outlier', () => {
  const base = [makeSummary(), makeSummary(), makeSummary()];
  const head = [
    makeSummary(),
    makeSummary({ tick_windows: [{ window: 1, ticks: 100, mean_ms: 25.0, p99_ms: 40.0 }] }),
    makeSummary({ tick_windows: [{ window: 1, ticks: 100, mean_ms: 10.2, p99_ms: 15.1 }] }),
  ];
  const report = evaluateGate(base, head);
  assert.equal(report.ok, true);
});

test('fails when required scenario measurements are missing', () => {
  const missingTraffic = evaluateGate([makeSummary()], [makeSummary({ traffic: [] })]);
  assert.equal(missingTraffic.ok, false);
  assert.match(missingTraffic.errors[0], /missing bot traffic/);

  const missingBoot = evaluateGate([makeSummary({ boots: [] })], [makeSummary()]);
  assert.equal(missingBoot.ok, false);
  assert.match(missingBoot.errors[0], /missing ready boot/);
});

test('CLI exits 0 on pass, writes summary markdown, and exits 1 on regression', () => {
  const dir = mkdtempSync(join(tmpdir(), 'perf-gate-test-'));
  try {
    const baseFile = join(dir, 'base.json');
    const passFile = join(dir, 'pass.json');
    const failFile = join(dir, 'fail.json');
    const summaryOut = join(dir, 'summary.md');
    const sample = join(dir, 'sample.json');
    writeFileSync(baseFile, JSON.stringify(makeSummary()));
    writeFileSync(passFile, JSON.stringify(makeSummary({ peak_rss_bytes: 195 * 1024 * 1024 })));
    writeFileSync(failFile, JSON.stringify(makeSummary({ peak_rss_bytes: 220 * 1024 * 1024 })));

    execFileSync(process.execPath, [
      'scripts/perf-gate.mjs',
      '--base', baseFile,
      '--head', passFile,
      '--summary-out', summaryOut, '--json-out', sample,
    ], { encoding: 'utf8' });
    const result = JSON.parse(readFileSync(sample, 'utf8'));
    assert.deepEqual(result.metrics.find(row => row.key === 'peak_rss_mb'),
      { key: 'peak_rss_mb', base: 200, head: 195 });
    assert.match(readFileSync(summaryOut, 'utf8'), /Result: \*\*PASS\*\*/);

    assert.throws(() => {
      execFileSync(process.execPath, [
        'scripts/perf-gate.mjs',
        '--base', baseFile,
        '--head', failFile,
      ], { encoding: 'utf8', stdio: 'pipe' });
    });

    // Same build inputs on both sides: metric deltas are noise, so only scenario checks can fail.
    const aa = execFileSync(process.execPath, [
      'scripts/perf-gate.mjs', '--base', baseFile, '--head', failFile, '--report-only', '--json-out', sample,
    ], { encoding: 'utf8' });
    assert.deepEqual(JSON.parse(readFileSync(sample, 'utf8')), result);
    assert.match(aa, /Result: \*\*REPORT ONLY\*\*/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('--partial compares what a boot-only scenario measured', () => {
  const bootOnly = (cold, warm) => ({
    inputs: { mods: ['create'] }, loaded_mod_counts: [1, 1], peak_rss_bytes: 300 * 1024 * 1024,
    boots: [{ event: 'ready', seconds: cold }, { event: 'ready', seconds: warm }],
  });
  const strict = evaluateGate([bootOnly(10, 6)], [bootOnly(10, 3)]);
  assert.equal(strict.ok, false);

  const report = evaluateGate([bootOnly(10, 6), bootOnly(11, 6)], [bootOnly(10, 3), bootOnly(10, 3)], { partial: true });
  assert.deepEqual(report.errors, []);
  assert.deepEqual(report.rows.map((r) => r.key), ['peak_rss_mb', 'boot_s', 'warm_boot_s']);
  assert.equal(report.rows.find((r) => r.key === 'warm_boot_s').deltaPct, -50);

  const unloaded = evaluateGate([bootOnly(10, 6)], [{ ...bootOnly(10, 3), loaded_mod_counts: [0] }], { partial: true });
  assert.match(unloaded.errors[0], /loaded_mod_counts/);

  const full = evaluateGate([makeSummary()], [makeSummary()]);
  assert.equal(full.rows.some((r) => r.key === 'boot_s'), false);
});

test('game-state probes fail the gate only outside the base runs plus slack', () => {
  const withProbes = (items) => makeSummary({ probes: { items } });
  const bases = [withProbes(400), withProbes(410), withProbes(405)];
  // Slack is 2% of 410 = 8.2, so 418 stays within the base range and 419 leaves it.
  assert.equal(evaluateGate(bases, [withProbes(418), withProbes(418), withProbes(418)]).ok, true);
  const changed = evaluateGate(bases, [withProbes(419), withProbes(419), withProbes(419)]);
  assert.equal(changed.ok, false);
  assert.equal(changed.probes[0].status, 'DIFFERS');
  assert.match(formatMarkdown({ ...changed, partial: true, pairs: 3 }), /BEHAVIOUR CHANGED\*\*: items/);
  assert.equal(evaluateGate(bases, [makeSummary()]).probes[0].status, 'MISSING');
});

test('top packets rank by KiB/min summed over bots, with custom payload channels', () => {
  const bots = (chunkBytes, channelBytes) => ({
    traffic: [
      { name: 'a', seconds: 60, frames_by_packet_id: [{ packet_id: 39, packet: 'level_chunk_with_light', frames: 4, wire_bytes: chunkBytes }, { packet_id: 112, frames: 1, wire_bytes: 1024 }] },
      { name: 'b', seconds: 30, frames_by_packet_id: [{ packet_id: 39, packet: 'level_chunk_with_light', frames: 2, wire_bytes: chunkBytes / 2 }], custom_payload_channels: [{ channel: 'create:main', frames: 3, wire_bytes: channelBytes }] },
    ],
  });
  const rows = comparePackets([bots(10240, 512)], [bots(5120, 1024)], 2);
  assert.deepEqual(rows.map((r) => r.name), ['level_chunk_with_light', 'custom_payload create:main']);
  assert.equal(rows[0].base, 20);
  assert.equal(rows[0].head, 10);
  assert.equal(rows[1].head, 2);
  assert.deepEqual(comparePackets([bots(0, 0)], [bots(0, 0)]).find((r) => r.name === '0x70'), { name: '0x70', base: 1, head: 1 });
  const md = formatMarkdown({ ...evaluateGate([makeSummary(bots(10240, 512))], [makeSummary(bots(5120, 512))], { partial: true }), partial: true, pairs: 1 });
  assert.match(md, /\| level_chunk_with_light \| 20\.0 \| 10\.0 \| -50\.0% \|/);
});

function receiptFixture(server = 'a', overrides = {}) {
  const input = {
    exe: { path: 'PRIVATE-PATH', bytes: 1001, sha256: server.repeat(64) },
    bot: { path: 'PRIVATE-PATH', bytes: 1002, sha256: 'c'.repeat(64) },
    scenario: { path: 'PRIVATE-PATH', bytes: 1003, sha256: 'd'.repeat(64) },
    asset_jars: [{ path: 'PRIVATE-ASSET', sha256: 'e'.repeat(64) }],
    credential: 'PRIVATE-TOKEN',
    mods: [], server_commit: '012345678', harness_commit: 'f'.repeat(40),
    cpu: 'Intel(R) Xeon(R) CPU @ 2.80GHz', os: 'Unix 6.11.0.1018',
    logical_processors: 4, started_utc: '2026-12-26T20:47:42.1234567Z',
    port: 26161, seed: 20261126, view_distance: 10, simulation_distance: 10,
    bot_companion_flags: 131071,
    ...overrides,
  };
  return makeSummary({ inputs: input });
}

test('final performance receipt projects only measured per-run data and bounded provenance', () => {
  const a = receiptFixture();
  const b = receiptFixture('b', { port: 26163 });
  b.tick_windows = [{ ticks: 50, mean_ms: 6, p99_ms: 7 }];
  b.windows = [{ seconds: 24, cpu_seconds: 12, steady_rss_bytes: 190 * 1024 * 1024, tps: 19.25 }];
  const cacheKey = 'perf-gate-base-ubuntu-24.04-' + '1'.repeat(40);
  const baselineMatch = 'same build inputs as ' + '1'.repeat(40);
  const receipt = buildPerfGateReceipt([a, a], [b, b], {
    baseSha: '1'.repeat(40), headSha: '2'.repeat(40),
    runId: '52006493201', runAttempt: '1', cacheKey, baselineMatch,
  });
  assert.deepEqual(receipt.baseline_cache, { restored_key: cacheKey, resolution: baselineMatch });
  assert.equal(receipt.base_sha, '1'.repeat(40));
  assert.equal(receipt.head_sha, '2'.repeat(40));
  assert.deepEqual(receipt.pairs.map(p => p.pair), [1, 2]);
  const { base, head } = receipt.pairs[0];
  assert.deepEqual(base.server, { sha256: 'a'.repeat(64), bytes: 1001 });
  assert.deepEqual(head.server, { sha256: 'b'.repeat(64), bytes: 1001 });
  assert.deepEqual(head.bot, { sha256: 'c'.repeat(64), bytes: 1002 });
  assert.deepEqual(head.scenario, { sha256: 'd'.repeat(64), bytes: 1003 });
  assert.equal(base.cpu, a.inputs.cpu);
  assert.equal(base.os, a.inputs.os);
  assert.equal(base.logical_processors, 4);
  assert.equal(base.server_commit_argument, '012345678');
  assert.equal(base.tick_reports, 2);
  assert.equal(base.measured_ticks, 200);
  assert.equal(head.port, 26163);
  assert.equal(head.measured_ticks, 50);
  assert.equal(head.last_window_tps, 19.25);
  assert.equal(head.metrics.tick_mean_ms, 6);
  assert.equal(head.metrics.tick_p99_ms, 7);
  assert.equal(head.metrics.cpu_seconds, 12);
  assert.equal(head.metrics.steady_rss_mb, 190);
  assert.equal(head.staged_mod_count, 0);
  assert.doesNotMatch(JSON.stringify(receipt), /PRIVATE-|asset_jars|credential|"path"/);

  const invalid = receiptFixture('a', {
    exe: { sha256: 'a'.repeat(64) + '\n', bytes: 1001 }, cpu: 'AMD /PRIVATE-PATH',
    os: 'Unix 6.11.0\n', server_commit: 'PRIVATE-TOKEN',
    port: 70000, logical_processors: -1,
  });
  invalid.tick_windows = [{ mean_ms: 10, p99_ms: 15 }];
  const malformed = buildPerfGateReceipt([invalid], [], {
    cacheKey: 'PRIVATE-PATH', baselineMatch: 'exact\n', runId: 'PRIVATE-TOKEN',
  });
  assert.deepEqual(malformed.baseline_cache, { restored_key: null, resolution: null });
  assert.equal(malformed.run_id, null);
  for (const key of ['server', 'cpu', 'os', 'port', 'server_commit_argument',
    'logical_processors', 'measured_ticks']) assert.equal(malformed.pairs[0].base[key], null, key);
  assert.equal(malformed.pairs[0].head, null);
  assert.doesNotMatch(JSON.stringify(malformed), /PRIVATE-/);
});

test('CI receipt is final-comparison only and does not change pass/fail or Pages sample', () => {
  const dir = mkdtempSync(join(tmpdir(), 'perf-gate-receipt-test-'));
  try {
    const base = join(dir, 'base.json');
    const pass = join(dir, 'pass.json');
    const fail = join(dir, 'fail.json');
    const missing = join(dir, 'missing.json');
    const markdown = join(dir, 'summary.md');
    const sample = join(dir, 'sample.json');
    const a = receiptFixture();
    const b = receiptFixture('b', { port: 26163 });
    writeFileSync(base, JSON.stringify(a));
    writeFileSync(pass, JSON.stringify(b));
    writeFileSync(fail, JSON.stringify({ ...b, peak_rss_bytes: 220 * 1024 * 1024 }));
    writeFileSync(missing, JSON.stringify({ ...b, tick_windows: [] }));
    const env = { ...process.env, MODDEDMC_PERF_GATE_RECEIPT: '1',
      BASE: '1'.repeat(40), GITHUB_SHA: '2'.repeat(40),
      PERF_GATE_CACHE_MATCHED_KEY: 'perf-gate-base-ubuntu-24.04-' + '3'.repeat(40),
      PERF_GATE_BASELINE_MATCH: 'rebuilt (cache had ' + '3'.repeat(40) + ')' };
    const call = (args) => spawnSync(process.execPath, ['scripts/perf-gate.mjs', ...args],
      { env, encoding: 'utf8' });
    const comparison = (head, extra = []) => call(['--base', base, '--head', head, ...extra]);
    const readReceipt = (result) => JSON.parse(result.stdout.match(/^Perf gate receipt: (.+)$/m)[1]);

    const intermediate = comparison(fail);
    assert.equal(intermediate.status, 1);
    assert.doesNotMatch(intermediate.stdout, /Perf gate receipt:/);

    const finalArgs = ['--summary-out', markdown, '--json-out', sample];
    const accepted = comparison(pass, finalArgs);
    assert.equal(accepted.status, 0);
    assert.equal(readReceipt(accepted).pairs[0].head.server.sha256, 'b'.repeat(64));
    assert.match(readFileSync(markdown, 'utf8'), /Per-run performance diagnostic \(informational\)/);
    const pages = readFileSync(sample, 'utf8');
    assert.doesNotMatch(pages, /baseline_cache|sha256|logical_processors/);

    const rejected = comparison(fail, finalArgs);
    assert.equal(rejected.status, 1);
    assert.equal(readReceipt(rejected).pairs[0].head.metrics.peak_rss_mb, 220);
    assert.equal(readFileSync(sample, 'utf8'), pages);
    const incomplete = comparison(missing, finalArgs);
    assert.equal(incomplete.status, 1);
    assert.equal(readReceipt(incomplete).pairs[0].head.metrics.tick_p99_ms, null);
    const aa = comparison(fail, [...finalArgs, '--report-only']);
    assert.equal(aa.status, 0);
    assert.equal(readReceipt(aa).comparison, 'report-only');
    assert.equal(readFileSync(sample, 'utf8'), pages);

    // An unavailable diagnostic is informational even with a successful gate comparison.
    const tooMany = call(['--base', ...Array(5).fill(base), '--head', ...Array(5).fill(pass),
      '--summary-out', markdown]);
    assert.equal(tooMany.status, 0);
    assert.match(tooMany.stderr, /Could not retain optional per-run performance receipt/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
