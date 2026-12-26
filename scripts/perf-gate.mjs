// Compare perf.ps1 summary.json files for the CI regression gate (#2616).
//   node scripts/perf-gate.mjs --base b1.json [b2.json ...] --head h1.json [h2.json ...] \
//     [--max-regression-pct 5] [--summary-out path.md] [--json-out path.json] [--report-only] [--partial]
// --report-only: base and PR share every build input (an A/A noise sample); only scenario checks fail.
// --partial: compare whatever every run measured (boot-only scenarios, say) and add the boot rows;
//   scripts/perf-ab.sh uses it. The CI gate never does, so its checks stay strict.
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

export const DEFAULT_MAX_REGRESSION_PCT = 5;

const METRICS = [
  { key: 'tick_mean_ms', label: 'Tick mean', unit: 'ms', digits: 2 },
  // p99 of a 40 s run swings with runner noise: identical base and PR binaries measured +8.8% over
  // four interleaved pairs (#2888). Below that a p99 "regression" is indistinguishable from noise.
  { key: 'tick_p99_ms', label: 'Tick p99', unit: 'ms', digits: 2, minLimitPct: 15 },
  { key: 'cpu_seconds', label: 'CPU time', unit: 's', digits: 2 },
  { key: 'steady_rss_mb', label: 'Steady RSS', unit: 'MB', digits: 1 },
  { key: 'peak_rss_mb', label: 'Peak RSS', unit: 'MB', digits: 1 },
  // Linux-only split of steady RSS, for attribution in A/B reports; not gated.
  { key: 'steady_anon_mb', label: 'Steady RSS anon', unit: 'MB', digits: 1, partialOnly: true },
  { key: 'steady_file_mb', label: 'Steady RSS file', unit: 'MB', digits: 1, partialOnly: true },
  { key: 'wire_kib_per_min', label: 'Wire traffic', unit: 'KiB/min', digits: 1 },
  { key: 'storage_kib', label: 'World storage', unit: 'KiB', digits: 1 },
  // Boot rows only in --partial: boot time swings too much on CI runners to gate on.
  { key: 'boot_s', label: 'Cold boot', unit: 's', digits: 2, partialOnly: true },
  { key: 'warm_boot_s', label: 'Warm boot (2nd start)', unit: 's', digits: 2, partialOnly: true },
];

const mib = (bytes) => (Number.isFinite(bytes) && bytes > 0 ? bytes / (1024 * 1024) : null);

export function median(values) {
  const sorted = values.filter(v => Number.isFinite(v)).sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

function mean(values) {
  const valid = values.filter(v => Number.isFinite(v));
  if (valid.length === 0) return null;
  return valid.reduce((acc, v) => acc + v, 0) / valid.length;
}

export function extractMetrics(summary, label = 'summary') {
  const errors = [];
  if (!summary || typeof summary !== 'object') {
    return { metrics: null, errors: [`${label}: expected a JSON object`] };
  }

  const boots = Array.isArray(summary.boots) ? summary.boots : [];
  if (boots.length === 0 || !Number.isFinite(boots[0]?.seconds) || boots[0].seconds <= 0) {
    errors.push(`${label}: missing ready boot measurement`);
  }

  const tickWindows = Array.isArray(summary.tick_windows) ? summary.tick_windows : [];
  const tickMean = mean(tickWindows.map(w => w?.mean_ms));
  const tickP99 = median(tickWindows.map(w => w?.p99_ms));
  if (tickMean === null || tickP99 === null) {
    errors.push(`${label}: missing tick_windows measurements`);
  }

  const windows = Array.isArray(summary.windows) ? summary.windows : [];
  const lastWindow = windows.at(-1);
  const cpuSeconds = Number.isFinite(lastWindow?.cpu_seconds) ? lastWindow.cpu_seconds : null;
  const steadyRssMb = Number.isFinite(lastWindow?.steady_rss_bytes) && lastWindow.steady_rss_bytes > 0
    ? lastWindow.steady_rss_bytes / (1024 * 1024)
    : null;
  if (cpuSeconds === null || steadyRssMb === null) {
    errors.push(`${label}: missing measurement window cpu_seconds or steady_rss_bytes`);
  }

  const peakRssMb = Number.isFinite(summary.peak_rss_bytes) && summary.peak_rss_bytes > 0
    ? summary.peak_rss_bytes / (1024 * 1024)
    : null;
  if (peakRssMb === null) {
    errors.push(`${label}: missing peak_rss_bytes`);
  }

  const traffic = Array.isArray(summary.traffic) ? summary.traffic : [];
  const wireKibPerMin = traffic.length > 0
    ? traffic.reduce((sum, entry) => sum + (Number.isFinite(entry?.bytes_per_minute) ? entry.bytes_per_minute : NaN), 0) / 1024
    : null;
  if (wireKibPerMin === null || !Number.isFinite(wireKibPerMin) || wireKibPerMin <= 0) {
    errors.push(`${label}: missing bot traffic bytes_per_minute`);
  }

  const storageBytes = summary.storage?.bytes;
  const storageKib = Number.isFinite(storageBytes) && storageBytes > 0 ? storageBytes / 1024 : null;
  if (storageKib === null) {
    errors.push(`${label}: missing world storage.bytes`);
  }

  const expectedMods = Array.isArray(summary.inputs?.mods) ? summary.inputs.mods.length : 0;
  const loadedCounts = Array.isArray(summary.loaded_mod_counts) ? summary.loaded_mod_counts : [];
  if (expectedMods > 0 && (loadedCounts.length === 0 || loadedCounts.some(c => c !== expectedMods))) {
    errors.push(`${label}: staged ${expectedMods} mods but loaded_mod_counts=${JSON.stringify(loadedCounts)}`);
  }

  const metrics = {
    tick_mean_ms: tickMean,
    tick_p99_ms: tickP99,
    cpu_seconds: cpuSeconds,
    steady_rss_mb: steadyRssMb,
    peak_rss_mb: peakRssMb,
    steady_anon_mb: mib(lastWindow?.steady_anon_bytes),
    steady_file_mb: mib(lastWindow?.steady_file_bytes),
    wire_kib_per_min: wireKibPerMin,
    storage_kib: storageKib,
    boot_s: Number.isFinite(boots[0]?.seconds) ? boots[0].seconds : null,
    warm_boot_s: Number.isFinite(boots[1]?.seconds) ? boots[1].seconds : null,
  };
  if (errors.length > 0) {
    return { metrics: null, partial: metrics, errors };
  }

  return {
    partial: metrics,
    metrics: {
      tick_mean_ms: tickMean,
      tick_p99_ms: tickP99,
      cpu_seconds: cpuSeconds,
      steady_rss_mb: steadyRssMb,
      peak_rss_mb: peakRssMb,
      wire_kib_per_min: wireKibPerMin,
      storage_kib: storageKib,
      boot_s: boots[0].seconds,
    },
    errors: [],
  };
}

// Probes are game-state counts a scenario records after its window. Runs differ in timing, so a
// count only differs when the head median leaves the base runs' range plus 2% (at least 1).
export function compareProbes(baseSummaries, headSummaries) {
  const names = new Set([...baseSummaries, ...headSummaries].flatMap((s) => Object.keys(s?.probes ?? {})));
  return [...names].sort().map((name) => {
    const base = baseSummaries.map((s) => s?.probes?.[name]);
    const head = headSummaries.map((s) => s?.probes?.[name]);
    if (![...base, ...head].every(Number.isFinite)) return { name, base, head, status: 'MISSING' };
    const slack = Math.max(1, 0.02 * Math.max(...base.map(Math.abs)));
    const headMedian = median(head);
    const same = headMedian >= Math.min(...base) - slack && headMedian <= Math.max(...base) + slack;
    return { name, base, head, status: same ? 'SAME' : 'DIFFERS' };
  });
}

// Bytes per minute each packet type (and each custom payload channel) sent the bots, summed over
// bots, so a wire-traffic change can be traced to the packets that carry it. Not gated.
function packetRates(summary) {
  const rates = new Map();
  for (const bot of Array.isArray(summary?.traffic) ? summary.traffic : []) {
    if (!(bot?.seconds > 0)) continue;
    const add = (name, bytes) => rates.set(name, (rates.get(name) ?? 0) + (bytes * 60) / bot.seconds);
    for (const p of bot.frames_by_packet_id ?? []) add(p.packet ?? `0x${p.packet_id.toString(16)}`, p.wire_bytes);
    for (const c of bot.custom_payload_channels ?? []) add(`custom_payload ${c.channel}`, c.wire_bytes);
  }
  return rates;
}

export function comparePackets(baseSummaries, headSummaries, limit = 10) {
  const base = baseSummaries.map(packetRates);
  const head = headSummaries.map(packetRates);
  const names = new Set([...base, ...head].flatMap((r) => [...r.keys()]));
  const kib = (side, name) => median(side.map((r) => (r.get(name) ?? 0) / 1024));
  return [...names]
    .map((name) => ({ name, base: kib(base, name), head: kib(head, name) }))
    .sort((a, b) => Math.max(b.base, b.head) - Math.max(a.base, a.head) || a.name.localeCompare(b.name))
    .slice(0, limit);
}

export function evaluateGate(baseSummaries, headSummaries, options = {}) {
  const maxRegressionPct = options.maxRegressionPct ?? DEFAULT_MAX_REGRESSION_PCT;
  const errors = [];

  if (!Array.isArray(baseSummaries) || baseSummaries.length === 0) {
    errors.push('at least one --base summary is required');
  }
  if (!Array.isArray(headSummaries) || headSummaries.length === 0) {
    errors.push('at least one --head summary is required');
  }
  if (errors.length > 0) {
    return { ok: false, maxRegressionPct, rows: [], regressions: [], errors };
  }

  const partial = options.partial === true;
  const baseExtracted = baseSummaries.map((s, i) => extractMetrics(s, `base[${i}]`));
  const headExtracted = headSummaries.map((s, i) => extractMetrics(s, `head[${i}]`));
  for (const item of [...baseExtracted, ...headExtracted]) {
    // A partial comparison skips metrics a run didn't measure, but a mod that failed to load still fails.
    errors.push(...item.errors.filter((e) => !partial || !/: missing /.test(e)));
  }
  if (errors.length > 0) {
    return { ok: false, maxRegressionPct, rows: [], regressions: [], errors };
  }

  const rows = [];
  const regressions = [];
  for (const spec of METRICS) {
    if (spec.partialOnly && !partial) continue;
    const values = (side) => side.map(x => (partial ? x.partial : x.metrics)[spec.key]);
    if (partial && ![...values(baseExtracted), ...values(headExtracted)].every(Number.isFinite)) continue;
    const baseVal = median(values(baseExtracted));
    const headVal = median(values(headExtracted));
    const deltaPct = baseVal > 0 ? ((headVal - baseVal) / baseVal) * 100 : 0;
    const limitPct = Math.max(maxRegressionPct, spec.minLimitPct ?? 0);
    const regressed = deltaPct > limitPct;
    const row = {
      key: spec.key,
      label: spec.label,
      unit: spec.unit,
      digits: spec.digits,
      base: baseVal,
      head: headVal,
      deltaPct,
      limitPct,
      status: regressed ? 'FAIL' : 'PASS',
    };
    rows.push(row);
    if (regressed) regressions.push(row);
  }

  if (partial && rows.length === 0) errors.push('no metric was measured by every base and head run');
  const probes = compareProbes(baseSummaries, headSummaries);
  const behaviourChanged = probes.some((p) => p.status !== 'SAME');
  return {
    ok: regressions.length === 0 && errors.length === 0 && !behaviourChanged,
    probes,
    packets: comparePackets(baseSummaries, headSummaries),
    maxRegressionPct,
    rows,
    regressions,
    errors,
  };
}

export function formatMarkdown(report) {
  const lines = [
    `## CI Performance Regression Gate (default limit: +${report.maxRegressionPct.toFixed(1)}%)`,
    '',
  ];
  if (report.errors.length > 0) {
    lines.push('**Scenario validation failed:**', '');
    for (const err of report.errors) lines.push(`- ${err}`);
    lines.push('');
    return `${lines.join('\n')}\n`;
  }
  lines.push('| Metric | Base | PR | Delta | Limit | Status |');
  lines.push('| :--- | ---: | ---: | ---: | ---: | :---: |');
  for (const row of report.rows) {
    const sign = row.deltaPct >= 0 ? '+' : '';
    lines.push(
      `| ${row.label} | ${row.base.toFixed(row.digits)} ${row.unit} | ${row.head.toFixed(row.digits)} ${row.unit} | ${sign}${row.deltaPct.toFixed(2)}% | +${row.limitPct.toFixed(1)}% | ${row.status} |`,
    );
  }
  lines.push('');
  if (report.packets?.length) {
    lines.push('| Top packets (KiB/min) | Base | PR | Delta |', '| :--- | ---: | ---: | ---: |');
    for (const p of report.packets) {
      const delta = p.base > 0 ? `${p.head >= p.base ? '+' : ''}${(((p.head - p.base) / p.base) * 100).toFixed(1)}%` : 'new';
      lines.push(`| ${p.name} | ${p.base.toFixed(1)} | ${p.head.toFixed(1)} | ${delta} |`);
    }
    lines.push('');
  }
  const changed = (report.probes ?? []).filter((p) => p.status !== 'SAME');
  if (report.probes?.length) {
    lines.push('| Game state | Base runs | PR runs | Status |', '| :--- | ---: | ---: | :---: |');
    for (const p of report.probes) lines.push(`| ${p.name} | ${p.base.join(', ')} | ${p.head.join(', ')} | ${p.status} |`);
    lines.push('');
  }
  if (changed.length > 0) {
    lines.push(`**BEHAVIOUR CHANGED**: ${changed.map((p) => p.name).join(', ')}. A pure optimisation leaves these where the base runs put them; find out why before opening the PR.`, '');
  }
  if (report.partial) {
    lines.push(`Result: **A/B REPORT** from ${report.pairs} interleaved pair(s): medians per side. Treat a delta smaller than the spread between pairs as noise.`);
  } else if (report.reportOnly) {
    lines.push('Result: **REPORT ONLY**: base and PR share every build input, so the deltas are runner noise; only the scenario checks gate this run.');
  } else if (report.ok) {
    lines.push('Result: **PASS** (all scenario checks passed; no metric regressed over its limit).');
  } else {
    const names = report.regressions.map(r => `${r.label} (+${r.deltaPct.toFixed(2)}%, limit +${r.limitPct.toFixed(1)}%)`).join(', ');
    lines.push(names ? `Result: **FAIL** — regression over its limit: ${names}.` : "Result: **FAIL**: game state changed.");
  }
  return `${lines.join('\n')}\n`;
}


const receiptHash = (value, digits) => typeof value === 'string' && value.length === digits
  && value.match(/^[0-9a-f]+$/)?.[0] === value ? value : null;
const receiptInteger = (value, min = 0, max = Number.MAX_SAFE_INTEGER) =>
  Number.isSafeInteger(value) && value >= min && value <= max ? value : null;
const receiptNumber = (value) => Number.isFinite(value) && value >= 0 ? value : null;
const receiptText = (value, pattern) => typeof value === 'string' && value.match(pattern)?.[0] === value
  ? value : null;

function receiptArtifact(value) {
  const sha256 = receiptHash(value?.sha256, 64);
  const bytes = receiptInteger(value?.bytes, 1);
  // Deliberately do not retain paths from the local input manifest.
  return sha256 && bytes !== null ? { sha256, bytes } : null;
}

function receiptRun(summary) {
  if (!summary || typeof summary !== 'object') return null;
  const inputs = summary.inputs;
  const ticks = Array.isArray(summary.tick_windows) && summary.tick_windows.length <= 4096
    ? summary.tick_windows : null;
  const tickCounts = ticks?.map(t => receiptInteger(t?.ticks, 1));
  const measuredTicks = tickCounts?.every(n => n !== null)
    ? receiptInteger(tickCounts.reduce((n, count) => n + count, 0)) : null;
  const window = Array.isArray(summary.windows) ? summary.windows.at(-1) : null;
  const partial = extractMetrics(summary).partial;
  const metricKeys = ['tick_mean_ms', 'tick_p99_ms', 'cpu_seconds', 'steady_rss_mb',
    'peak_rss_mb', 'wire_kib_per_min', 'storage_kib'];
  return {
    server: receiptArtifact(inputs?.exe), bot: receiptArtifact(inputs?.bot),
    scenario: receiptArtifact(inputs?.scenario),
    // This is the argument supplied by the caller, not an assertion about how the binary was built.
    server_commit_argument: receiptText(inputs?.server_commit, /^[0-9a-f]{7,40}$/),
    harness_commit: receiptHash(inputs?.harness_commit, 40),
    cpu: receiptText(inputs?.cpu, /^(?:AMD|Intel|ARM|Ampere|Apple|Linux CPU|macOS CPU)[A-Za-z0-9 .():_+@-]{0,151}$/),
    os: receiptText(inputs?.os, /^(?:Unix|Microsoft Windows NT|Mac OS X) [0-9.]{1,64}$/),
    logical_processors: receiptInteger(inputs?.logical_processors, 1, 65536),
    started_utc: receiptText(inputs?.started_utc, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,7})?(?:Z|\+00:00)$/),
    port: receiptInteger(inputs?.port, 1, 65535),
    seed: Number.isSafeInteger(inputs?.seed) ? inputs.seed : null,
    view_distance: receiptInteger(inputs?.view_distance, 3, 32),
    simulation_distance: receiptInteger(inputs?.simulation_distance, 3, 32),
    bot_companion_flags: receiptInteger(inputs?.bot_companion_flags, 0, 0xffffffff),
    staged_mod_count: Array.isArray(inputs?.mods) ? inputs.mods.length : null,
    // Sum only the tick reports present in the summary, not the total simulated game ticks.
    tick_reports: ticks?.length ?? null, measured_ticks: measuredTicks,
    last_window_seconds: receiptNumber(window?.seconds), last_window_tps: receiptNumber(window?.tps),
    metrics: Object.fromEntries(metricKeys.map(key => [key, receiptNumber(partial?.[key])])),
  };
}

// An informational receipt for the *final* CI comparison. No files are opened, no inputs are
// hashed again, and none of these fields participates in the gate's verdict.
export function buildPerfGateReceipt(base, head, context = {}) {
  if (!Array.isArray(base) || !Array.isArray(head) || base.length > 4 || head.length > 4) {
    throw new Error('unexpected diagnostic pair count');
  }
  return {
    schema: 1,
    comparison: context.reportOnly === true ? 'report-only' : 'ab',
    base_sha: receiptHash(context.baseSha, 40), head_sha: receiptHash(context.headSha, 40),
    run_id: receiptText(context.runId, /^[1-9][0-9]{0,19}$/),
    run_attempt: receiptText(context.runAttempt, /^[1-9][0-9]{0,9}$/),
    baseline_cache: {
      restored_key: receiptText(context.cacheKey, /^perf-gate-base-ubuntu-24\.04-[0-9a-f]{40}$/),
      resolution: receiptText(context.baselineMatch,
        /^(?:exact|same build inputs as [0-9a-f]{40}|rebuilt \(cache had (?:[0-9a-f]{40}|nothing)\))$/),
    },
    pairs: Array.from({ length: Math.max(base.length, head.length) }, (_, i) => ({
      pair: i + 1, base: receiptRun(base[i]), head: receiptRun(head[i]),
    })),
  };
}

function parseArgs(argv) {
  const basePaths = [];
  const headPaths = [];
  let maxRegressionPct = DEFAULT_MAX_REGRESSION_PCT;
  let summaryOut = null;
  let jsonOut = null;
  let mode = null;
  let reportOnly = false;
  let partial = false;

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--base') {
      mode = 'base';
    } else if (arg === '--head') {
      mode = 'head';
    } else if (arg === '--max-regression-pct') {
      mode = null;
      maxRegressionPct = Number(argv[++i]);
      if (!Number.isFinite(maxRegressionPct) || maxRegressionPct <= 0) {
        throw new Error('--max-regression-pct must be a positive number');
      }
    } else if (arg === '--report-only') {
      mode = null;
      reportOnly = true;
    } else if (arg === '--partial') {
      mode = null;
      partial = true;
    } else if (arg === '--json-out') {
      mode = null;
      jsonOut = argv[++i];
    } else if (arg === '--summary-out') {
      mode = null;
      summaryOut = argv[++i];
    } else if (arg.startsWith('--')) {
      throw new Error(`unknown option: ${arg}`);
    } else if (mode === 'base') {
      basePaths.push(arg);
    } else if (mode === 'head') {
      headPaths.push(arg);
    } else {
      throw new Error(`unexpected positional argument: ${arg}`);
    }
  }
  return { basePaths, headPaths, maxRegressionPct, summaryOut, jsonOut, reportOnly, partial };
}

function readSummaries(paths) {
  return paths.map(filePath => JSON.parse(readFileSync(filePath, 'utf8')));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const { basePaths, headPaths, maxRegressionPct, summaryOut, jsonOut, reportOnly, partial } = parseArgs(process.argv.slice(2));
    const baseSummaries = readSummaries(basePaths);
    const headSummaries = readSummaries(headPaths);
    const report = evaluateGate(baseSummaries, headSummaries, { maxRegressionPct, partial });
    if (reportOnly && report.errors.length === 0) {
      report.reportOnly = true;
      report.ok = true;
    }
    if (partial) {
      report.partial = true;
      report.pairs = Math.min(basePaths.length, headPaths.length);
    }
    const markdown = formatMarkdown(report);
    process.stdout.write(markdown);
    if (summaryOut) {
      appendFileSync(summaryOut, markdown, 'utf8');
    }
    if (jsonOut && report.ok && !reportOnly && !partial) {
      const metrics = report.rows.map(({ key, base, head }) => ({ key, base, head }));
      try {
        writeFileSync(jsonOut, JSON.stringify({
          schema: 1, pairs: Math.min(basePaths.length, headPaths.length), metrics,
          sha: process.env.GITHUB_SHA, base_sha: process.env.BASE, pr: Number(process.env.PR_NUMBER),
        }));
      } catch (error) {
        // Publishing the optional Pages sample cannot change the regression verdict.
        console.warn(`Could not save benchmark sample: ${error.message}`);
      }
    }
    if (!report.ok) {
      process.exitCode = 1;
    }
    // The first A/B comparison does not pass --summary-out: it may still trigger
    // two more timed pairs. Only project the already-read inputs after the final
    // comparison, including a metric/validation failure, without changing its status.
    // A scenario that fails before comparison never reaches this optional receipt.
    if (summaryOut && process.env.MODDEDMC_PERF_GATE_RECEIPT === '1') {
      try {
        const receipt = buildPerfGateReceipt(baseSummaries, headSummaries, {
          reportOnly, baseSha: process.env.BASE, headSha: process.env.GITHUB_SHA,
          runId: process.env.GITHUB_RUN_ID, runAttempt: process.env.GITHUB_RUN_ATTEMPT,
          cacheKey: process.env.PERF_GATE_CACHE_MATCHED_KEY,
          baselineMatch: process.env.PERF_GATE_BASELINE_MATCH,
        });
        process.stdout.write(`Perf gate receipt: ${JSON.stringify(receipt)}\n`);
        appendFileSync(summaryOut, `\n### Per-run performance diagnostic (informational)\n\n\`\`\`json\n${JSON.stringify(receipt, null, 2)}\n\`\`\`\n`, 'utf8');
      } catch {
        // Diagnostics are never a new gate or a reason to change the original exit code.
        console.warn('Could not retain optional per-run performance receipt');
      }
    }
  } catch (error) {
    console.error(`perf-gate error: ${error.message}`);
    process.exitCode = 1;
  }
}
