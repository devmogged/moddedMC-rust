import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { comparisons, percent, recorded } from "../site/benchmarks.mjs";
import { availablePacks, detailRows, display, failures, hasComparison, rowsFor, suites } from "../site/comparison.mjs";

const now = "2026-12-12T08:00:00Z";
const run = {
  sha: "a".repeat(40), base_sha: "b".repeat(40), pr: 42, completed_at: now, pairs: 2,
  url: "https://github.com/devmogged/moddedMC-rust/actions/runs/42",
  scenarios: [{ name: "CI item flood", metrics: [{ name: "Tick p99", unit: "ms", base: 4, head: 3 }] }],
};
const feed = (...runs) => ({ schema: 1, generated_at: now, runs });

test("the PR archive includes only usable comparisons in date order", () => {
  const results = comparisons(feed(
    { ...run, pr: 41, completed_at: "2026-12-11T08:00:00Z" },
    { ...run, url: "javascript:alert(1)" },
    { ...run, scenarios: [{ name: "unusable", metrics: [{ name: "RSS", unit: "MB", base: 3, head: null }] }] },
    run,
  ));
  assert.deepEqual(results.map((r) => r.pr), [42, 41]);
  assert.equal(results[0].pairs, 2);
});

test("archive fallback never pairs unrelated pull requests", () => {
  const entry = { id: "ci-perf-gate-item-flood", columns: ["Build", "Tick (ms)"],
    rows: [["#9 Base", 10], ["#10 PR", 8]] };
  assert.equal(recorded([entry]), undefined);
});

const result = (subject, set, scenario, metrics) => ({ subject, set, scenario, metrics, ok: true });
const suite = {
  date: now, commit: "b".repeat(40), java_version: "26.3", runner: { cpu: "A < B & C", cores: 4 },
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

test("match only identical workloads in one run, always Java, main, ten merges ago", () => {
  assert.deepEqual(availablePacks(suite), ["none", "create", "mods"]);
  const [fresh, restart, idle] = rowsFor(suite, "none");
  assert.deepEqual(fresh.values, [10, 0.19, 0.27]);
  assert.deepEqual(restart.values, [8, 0.0227, 0.0255]);
  assert.equal(display(restart.values[1], restart.key), "22.7 ms");
  assert.equal(percent(restart.values[1], restart.values[2]), "-11.0%");
  assert.deepEqual(idle.values, [4, 3, 2]);
  assert.deepEqual(detailRows(fresh).find((r) => r.key === "warn_lines").values, [null, 0, null]);
  assert.equal(percent(1, 0), "—");
  assert.equal(percent(9.999, 10), "0.0%");
  assert.ok(!detailRows(fresh).some((r) => r.key === "boot_restart_s"));
  assert.deepEqual(rowsFor(suite, "create").map((r) => r.values), [[4, 5, null], [null, 7, null]]);
  assert.deepEqual(rowsFor(suite, "mods", "tick_mean_ms").map((r) => r.values), [[4, 5, null], [4, 8, null]]);
});

test("one pack failure is explained once and failed readings cannot supply a value", () => {
  const rejected = ["perf-boot", "suite/idle-player"].map((scenario, i) => ({
    subject: "main", set: "full", scenario, ok: false, metrics: { tick_mean_ms: 0, boot_restart_s: 9 },
    error: `Expected every staged mod to load (33 archives, reports: ${i ? "32" : "32, 32"}). See /home/runner/${i}`,
  }));
  const failed = { ...suite, results: [...suite.results, ...rejected] };
  assert.deepEqual(failures(failed, "full"), [
    { role: "main", text: "Only 32 of 33 mods loaded.", names: ["Startup", "1 idle player"] },
  ]);
  assert.ok(rowsFor(failed, "full").every((r) => r.values[1] === null));
});

test("an older suite, a PR pair and a short merge list never stand in for ten merges", () => {
  const legacy = { ...suite, reference: undefined, results: [suite.results[2]] };
  const partial = { ...suite, reference: { ...suite.reference, merges: suite.reference.merges.slice(1) } };
  const runs = suites(feed(legacy, partial, run), [{ ...suite, date: "2026-12-10" }]);
  assert.equal(runs.length, 2);
  assert.deepEqual(rowsFor(runs[0], "none")[0].values, [null, 0.19, null]);
  assert.equal(runs[1].reference.commit, suite.reference.commit);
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
  assert.match(svg, /Java.*Latest tested main.*10 perf merges ago/s);
  assert.match(svg, /8 s.*22\.7 ms.*25\.5 ms/s);
  assert.doesNotMatch(svg, /Base|Candidate|eeeeeeee/);
  assert.equal(render(feed(), [suite]), svg);
});
