import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  change, defaultWorkload, differentEndCounts, display, failures, hasComparison, metricRows, metrics, suites, workloads,
} from "../site/benchmarks.mjs";

const now = "2026-12-12T08:00:00Z";
const run = {
  sha: "a".repeat(40), base_sha: "b".repeat(40), pr: 42, completed_at: now, pairs: 2,
  url: "https://github.com/devmogged/moddedMC-rust/actions/runs/42",
  scenarios: [{ name: "CI item flood", metrics: [{ name: "Tick p99", unit: "ms", base: 4, head: 3 }] }],
};
const feed = (...runs) => ({ schema: 1, generated_at: now, runs });

const result = (subject, set, scenario, metrics) => ({ subject, set, scenario, metrics, ok: true });
const suite = {
  date: now, commit: "b".repeat(40), java_version: "26.3", runner: { cpu: "A < B & C", cores: 4 },
  mods: { none: 0, create: 1, full: 33 }, previous_mod_count: 33,
  settings: { seed: 20261126, view_distance: 10, simulation_distance: 10 },
  reference: { commit: "a".repeat(40), merges: Array.from({ length: 10 }, (_, i) =>
    ({ pr: i + 1, commit: String(i).repeat(40) })) },
  results: [
    result("previous", "none", "perf-boot", { boot_fresh_s: 0.27, boot_restart_s: 0.0255 }),
    result("java", "none", "perf-boot", { boot_fresh_s: 10, boot_restart_s: 8 }),
    result("main", "none", "perf-boot", { boot_fresh_s: 0.19, boot_restart_s: 0.0227, warn_lines: 0 }),
    result("java", "none", "suite/idle-player", { tick_mean_ms: 4, tps: 20 }),
    result("main", "none", "suite/idle-player", { tick_mean_ms: 3, tps: 20 }),
    result("previous", "none", "suite/idle-player", { tick_mean_ms: 2, tps: 20 }),
    result("main", "create", "suite/idle-player", { tick_mean_ms: 5 }),
    result("main", "create", "p1-create-train-10", { tick_mean_ms: 7 }),
    result("main", "mod/quark", "suite/idle-player", { tick_mean_ms: 8 }),
  ],
};

const find = (run, id) => workloads([run]).find((choice) => choice.id === id);
const metric = (choice, key) => metricRows(choice).find((row) => row.key === key);

test("each metric uses Java, measured main, earlier main and the change between the Rust builds", () => {
  const options = workloads(suites(feed(suite)));
  const idle = defaultWorkload(options);
  assert.equal(idle.id, "none/suite/idle-player");
  assert.deepEqual(metric(idle, "boot_fresh_s").values, [10, 0.19, 0.27]);
  const restart = metric(idle, "boot_restart_s");
  assert.deepEqual(restart.values, [8, 0.0227, 0.0255]);
  assert.equal(display(restart.values[1], restart.key), "22.7 ms");
  assert.equal(change(restart).percent, "−11%");
  assert.equal(change(restart).amount, "−2.8 ms");
  const tick = metric(idle, "tick_mean_ms");
  assert.deepEqual(tick.values, [4, 3, 2]);
  assert.deepEqual(change(tick), { delta: 1, percent: "+50%", amount: "+1 ms" });
  assert.equal(change(metric(idle, "tps")).percent, "0%");
  assert.deepEqual(metric(find(suite, "none/perf-boot"), "warn_lines").values, [null, 0, null]);
});

test("unmodded Java can run shared workloads but cannot supply a Create machine reading", () => {
  const shared = metric(find(suite, "create/suite/idle-player"), "tick_mean_ms");
  assert.deepEqual(shared.values, [4, 5, null]);
  assert.equal(change(shared), null);
  assert.deepEqual(metric(find(suite, "create/p1-create-train-10"), "tick_mean_ms").values, [null, 7, null]);
  assert.deepEqual(metric(find(suite, "mod/quark/suite/idle-player"), "tick_mean_ms").values, [4, 8, null]);
});

test("zero, missing and very small baselines remain distinguishable", () => {
  const diff = (a, b) => change({ key: "tick_mean_ms", values: [101, a, b] });
  assert.equal(diff(1, null), null);
  assert.deepEqual(diff(1, 0), { delta: 1, percent: null, amount: "+1 ms" });
  assert.equal(diff(0, 1).percent, "−100%");
  assert.equal(diff(9.999, 10).percent, "<0.1%");
  assert.equal(diff(9.999, 10).amount, "−0.001 ms");
  const cpu = change({ key: "cpu_pct_of_core", values: [100, 50, 40] });
  assert.equal(cpu.percent, "+25%");
  assert.equal(cpu.amount, "+10 pp");
});

test("one pack failure is explained once and failed readings cannot supply a value", () => {
  const rejected = ["perf-boot", "suite/idle-player"].map((scenario, i) => ({
    subject: "main", set: "full", scenario, ok: false, metrics: { tick_mean_ms: 0, boot_restart_s: 9 },
    error: `Expected every staged mod to load (33 archives, reports: ${i ? "32" : "32, 32"}). See /home/runner/${i}`,
  }));
  const failed = { ...suite, results: [...suite.results, ...rejected] };
  assert.deepEqual(failures(failed.results), [
    { roles: ["main"], text: "Only 32 of 33 mods loaded.", names: ["Startup", "1 idle player"] },
  ]);
  const rows = metricRows(find(failed, "full/suite/idle-player"));
  assert.ok(rows.length && rows.every((r) => r.values[1] === null && !change(r)));
  failed.results.push(...rejected.map((r) => ({ ...r, subject: "previous" })));
  assert.deepEqual(failures(failed.results), [
    { roles: ["main", "previous"], text: "Only 32 of 33 mods loaded.", names: ["Startup", "1 idle player"] },
  ]);
  failed.results.at(-1).error = "Expected every staged mod to load (33 archives, reports: 33).";
  const missing = failures(failed.results);
  assert.equal(missing.length, 3);
  assert.match(missing.at(-1).text, /did not confirm/);
});

test("startup keeps each trial and the summary uses the measured median", () => {
  const results = suite.results.slice(0, 3).map((r) => ({
    ...r, boot_pairs: [r.metrics, r.metrics, r.metrics],
  }));
  const choice = defaultWorkload(workloads([{ ...suite, results }]));
  assert.equal(choice.id, "none/perf-boot");
  assert.deepEqual(metric(choice, "boot_restart_s").values, [8, 0.0227, 0.0255]);
  assert.ok(choice.startup.every((r) => r.boot_pairs.length === 3));
});

test("a fixed-duration replay can leave different entity counts, including zero", () => {
  const results = ["java", "main", "previous"].map((s, i) =>
    result(s, "none", "lag-item-flood", { tick_mean_ms: 1, end_items: i ? 6250 : 8750, end_xp_orbs: 0 }));
  const flood = find({ ...suite, results }, "none/lag-item-flood");
  assert.deepEqual(metric(flood, "end_items").values, [8750, 6250, 6250]);
  assert.ok(differentEndCounts(flood));
  assert.deepEqual(metric(flood, "end_xp_orbs").values, [0, 0, 0]);
  results[0].ok = false;
  assert.equal(differentEndCounts(flood), false);
});

test("a Rust-only suite, PR pairs and short merge lists cannot substitute for a matched run", () => {
  const legacy = { ...suite, reference: undefined, results: [suite.results[2]] };
  const partial = { ...suite, reference: { ...suite.reference, merges: suite.reference.merges.slice(1) } };
  const unrelated = { id: "ci-perf-gate-item-flood", columns: ["Build", "Tick (ms)"],
    rows: [["#9 Base", 10], ["#10 PR", 8]] };
  assert.deepEqual(suites(feed(legacy, partial, run, unrelated)), []);
});

test("new CI replaces an older workload as a unit without filling gaps from other dates", () => {
  const newer = { ...suite, date: "2026-12-14", commit: "e".repeat(40),
    results: suite.results.slice(0, 6).filter((r) => r.subject !== "previous" || r.scenario === "perf-boot") };
  const choices = workloads(suites(feed(newer), [suite]));
  const idle = defaultWorkload(choices);
  assert.equal(idle.run, newer);
  assert.equal(choices.filter((c) => c.id === idle.id).length, 1);
  assert.deepEqual(metric(idle, "tick_mean_ms").values, [4, 3, null]);
  assert.equal(choices.find((c) => c.group === "mods").run, suite);
});

test("ambiguous runs are rejected and a failed attempt cannot displace a real comparison", () => {
  const bad = { ...suite.reference, merges: [...suite.reference.merges] };
  bad.merges[1] = { pr: 42, commit: bad.merges[0].commit };
  const unavailable = { ...suite, date: "2026-12-13", results: suite.results.map((r) =>
    r.subject === "java" ? { ...r, ok: false } : r) };
  const runs = suites(feed({ ...suite, reference: bad }, { ...suite, reference: { ...bad, merges: "0123456789" } },
    { ...suite, results: [...suite.results, suite.results[0]] }, unavailable, suite));
  assert.deepEqual(runs, [unavailable, suite]);
  assert.equal(runs.find(hasComparison), suite);
});

test("README SVG uses the newest matched run and escapes the runner name", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "site-benchmarks-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const input = join(dir, "feed.json"), output = join(dir, "chart.svg");
  const archive = join(dir, "recorded.json");
  const render = (data, saved = []) => {
    writeFileSync(input, JSON.stringify(data));
    writeFileSync(archive, JSON.stringify({ suites: saved }));
    execFileSync(process.execPath, ["scripts/site-benchmarks.mjs", input, output, archive]);
    return readFileSync(output, "utf8");
  };
  assert.match(render(feed(run)), /No three-way run/);
  const svg = render(feed(suite), [{ ...suite, date: "2026-12-10", commit: "e".repeat(40) }]);
  assert.match(svg, /A &lt; B &amp; C/);
  assert.match(svg, /Metric.*Java.*Latest main.*10 perf merges ago.*Change.*vs 10 merges ago/s);
  assert.match(svg, /8 s.*22\.7 ms.*25\.5 ms.*−11%/s);
  assert.doesNotMatch(svg, /Base|Candidate|eeeeeeee/);
  assert.equal(render(feed(), [suite]), svg);
});

test("the bundled run can supply every successful measurement without CI access", () => {
  const saved = JSON.parse(readFileSync(new URL("../docs/perf.json", import.meta.url), "utf8")).suites;
  const runs = suites(null, saved);
  assert.ok(runs.length && runs.length === saved.length);
  for (const snapshot of runs) {
    const shown = new Set();
    for (const choice of workloads([snapshot])) {
      for (const row of metricRows(choice)) {
        row.entries.forEach((entry, i) => {
          if (row.values[i] === null) return;
          assert.equal(row.values[i], entry.metrics[row.key]);
          shown.add(entry);
        });
      }
    }
    for (const entry of snapshot.results) {
      if (!entry.ok) {
        assert.ok(entry.error);
        assert.equal(entry.metrics, undefined);
        continue;
      }
      assert.ok(shown.has(entry), [entry.subject, entry.set, entry.scenario].join("/"));
      for (const [key, value] of Object.entries(entry.metrics)) {
        assert.ok(Object.hasOwn(metrics, key) && Number.isFinite(value) && value >= 0, key);
      }
      if (entry.boot_pairs) {
        for (const key of ["boot_fresh_s", "boot_restart_s"]) {
          const samples = entry.boot_pairs.map((pair) => pair[key]).sort((a, b) => a - b);
          const mid = Math.floor(samples.length / 2);
          assert.equal(entry.metrics[key], samples.length % 2 ? samples[mid] : (samples[mid - 1] + samples[mid]) / 2);
        }
      }
    }
  }
});
