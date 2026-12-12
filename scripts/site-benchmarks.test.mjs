import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { comparisons, recorded } from "../site/benchmarks.mjs";

const now = "2026-12-12T08:00:00Z";
const run = {
  sha: "a".repeat(40), base_sha: "b".repeat(40), pr: 42, completed_at: now, pairs: 2,
  url: "https://github.com/devmogged/moddedMC-rust/actions/runs/42",
  scenarios: [{ name: "CI item flood", metrics: [{ name: "Tick p99", unit: "ms", base: 4, head: 3 }] }],
};
const feed = (...runs) => ({ schema: 1, generated_at: now, runs });

test("Pages and the README choose the newest usable comparison", () => {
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

test("README SVG labels historical data and replaces it with escaped CI results", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "site-benchmarks-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const input = join(dir, "feed.json"), output = join(dir, "chart.svg");
  const render = (data) => {
    writeFileSync(input, JSON.stringify(data));
    execFileSync(process.execPath, ["scripts/site-benchmarks.mjs", input, output]);
    return readFileSync(output, "utf8");
  };
  assert.match(render(feed()), /Historical recording/);
  const svg = render(feed({ ...run, scenarios: [{ ...run.scenarios[0], name: "A < B & C" }] }));
  assert.match(svg, /A &lt; B &amp; C/);
  assert.match(svg, /-25\.0%/);
  assert.doesNotMatch(svg, /Historical recording/);
});
