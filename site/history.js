// Main over time: the benchmark suite (.github/workflows/perf-suite.yml) runs on main and site_perf_history.py
// publishes its records here. Without mods, with Create alone and with the full pack, so pack-only costs show.
import { escapeText as esc, number, percent } from "./benchmarks.mjs";

const $ = (id) => document.getElementById(id);
const repo = `https://github.com/${window.PROGRESS?.repo || "devmogged/moddedMC-rust"}`;
const SETS = [["none", "No mods"], ["create", "Create"], ["full", "Full pack"]];
const SCENARIOS = [
  ["perf-boot", "Boot"],
  ["perf-idle", "Idle, no players"],
  ["suite/idle-player", "Idle, 1 player"],
  ["suite/explore-1", "Exploring, 1 player"],
  ["suite/explore-5", "Exploring, 5 players"],
  ["suite/explore-10", "Exploring, 10 players"],
  ["lag-item-flood", "Item flood"],
  ["lag-mob-farm", "Mob farm"],
  ["lag-redstone-clocks", "Redstone clocks"],
  ["lag-pistons", "Pistons"],
  ["lag-villagers", "Villagers"],
];
// [key, label, unit, better]: better is "low", "high" or "" for counts that only describe the run.
const GROUPS = [
  ["Ticks", [
    ["tps", "TPS", "", "high"], ["tick_mean_ms", "Mean tick", "ms", "low"], ["tick_p50_ms", "Median tick", "ms", "low"],
    ["tick_p95_ms", "p95 tick", "ms", "low"], ["tick_p99_ms", "p99 tick", "ms", "low"], ["tick_max_ms", "Worst tick", "ms", "low"],
  ]],
  ["Resources", [
    ["cpu_pct_of_core", "CPU", "% of a core", "low"], ["steady_rss_mb", "Steady RSS", "MB", "low"],
    ["steady_private_mb", "Private memory", "MB", "low"], ["peak_rss_mb", "Peak RSS", "MB", "low"],
  ]],
  ["Players", [
    ["join_s", "Join", "s", "low"], ["join_bytes", "Join download", "bytes", "low"],
    ["wire_kib_per_min_per_player", "Traffic per player", "KiB/min", "low"],
  ]],
  ["World", [
    ["boot_fresh_s", "Boot, new world", "s", "low"], ["boot_restart_s", "Boot, restart", "s", "low"],
    ["loaded_chunks", "Loaded chunks", "", ""], ["stored_chunks", "Saved chunks", "", ""],
    ["storage_mb", "World on disk", "MB", "low"], ["bytes_per_chunk", "Disk per chunk", "bytes", "low"],
  ]],
  ["Log", [["warn_lines", "Warnings", "lines", "low"], ["error_lines", "Errors", "lines", "low"]]],
];
const REGRESSION = 0.1;
const TREND_RUNS = 30;
const label = (pairs, key) => pairs.find(([k]) => k === key)?.[1] ?? key;
const when = (iso) => iso.slice(0, 16).replace("T", " ") + " UTC";
const commit = (sha) => `<a href="${repo}/commit/${sha}"><code>${sha.slice(0, 8)}</code></a>`;

function result(run, set, scenario) {
  return run?.results.find((r) => r.set === set && r.scenario === scenario);
}

// Signed change, and whether it is a regression past the threshold.
function change(value, previous, better) {
  if (!Number.isFinite(value) || !Number.isFinite(previous) || previous === 0) return { text: "—", worse: false };
  const ratio = (value - previous) / previous;
  const worse = better === "low" ? ratio > REGRESSION : better === "high" ? ratio < -REGRESSION : false;
  return { text: percent(value, previous), worse };
}

function trend(runs, set, scenario, key) {
  const series = (s) => runs.map((run) => result(run, s, scenario)?.metrics?.[key]);
  const lines = [[series(set), "head"]];
  if (set !== "none") lines.push([series("none"), "base"]);
  const values = lines.flatMap(([v]) => v).filter(Number.isFinite);
  if (values.length < 2) return "";
  const lo = Math.min(...values), hi = Math.max(...values), span = hi - lo || 1;
  const x = (i) => runs.length > 1 ? (i * 100) / (runs.length - 1) : 50;
  const y = (v) => 30 - ((v - lo) * 28) / span;
  const paths = lines.map(([points, kind]) => {
    const d = points.map((v, i) => Number.isFinite(v) ? `${x(i).toFixed(2)},${y(v).toFixed(2)}` : null).filter(Boolean);
    return d.length > 1 ? `<polyline class="${kind}" points="${d.join(" ")}"/>` : "";
  }).join("");
  return `<svg viewBox="0 -1 100 33" preserveAspectRatio="none" aria-hidden="true">${paths}</svg>
    <small>${number(+lo.toPrecision(3))} – ${number(+hi.toPrecision(3))}</small>`;
}

function overview(latest, previous, picked) {
  const cells = (scenario) => SETS.map(([set, name]) => {
    const now = result(latest, set, scenario);
    if (!now) return `<td class="empty">—</td>`;
    const pressed = picked.set === set && picked.scenario === scenario;
    if (!now.ok) {
      return `<td><button type="button" class="cell failed" data-set="${set}" data-scenario="${esc(scenario)}"
        aria-pressed="${pressed}">Failed<span class="sr"> · ${esc(name)}</span></button></td>`;
    }
    const key = scenario === "perf-boot" ? "boot_restart_s" : "tick_mean_ms";
    const unit = scenario === "perf-boot" ? "s" : "ms";
    const value = now.metrics[key];
    const { text, worse } = change(value, result(previous, set, scenario)?.metrics?.[key], "low");
    return `<td><button type="button" class="cell${worse ? " worse" : ""}" data-set="${set}" data-scenario="${esc(scenario)}"
      aria-pressed="${pressed}">${Number.isFinite(value) ? `${number(+value.toFixed(2))} ${unit}` : "—"}
      <small>${worse ? "Worse " : ""}${text}</small><span class="sr"> · ${esc(name)}</span></button></td>`;
  }).join("");
  const rows = SCENARIOS.filter(([scenario]) => SETS.some(([set]) => result(latest, set, scenario)))
    .map(([scenario, name]) => `<tr><th scope="row">${esc(name)}</th>${cells(scenario)}</tr>`).join("");
  return `<div class="scroll" tabindex="0" role="region" aria-label="Latest suite run by workload">
    <table class="overview"><thead><tr><th scope="col">Workload <small>mean tick, or restart time for boot</small></th>
    ${SETS.map(([, name]) => `<th scope="col">${esc(name)}</th>`).join("")}</tr></thead><tbody>${rows}</tbody></table></div>`;
}

function detail(runs, picked) {
  const latest = runs.at(-1), previous = runs.at(-2);
  const now = result(latest, picked.set, picked.scenario);
  const title = `${label(SCENARIOS, picked.scenario)} · ${label(SETS, picked.set)}`;
  if (!now) return `<h4>${esc(title)}</h4><p>Not part of the latest run.</p>`;
  if (!now.ok) return `<h4>${esc(title)}</h4><p class="failed">Failed: ${esc(now.error || "no message")}</p>`;
  const before = result(previous, picked.set, picked.scenario);
  const window = runs.slice(-TREND_RUNS);
  const rows = GROUPS.map(([group, metrics]) => {
    const body = metrics.filter(([key]) => Number.isFinite(now.metrics[key])).map(([key, name, unit, better]) => {
      const value = now.metrics[key], was = before?.ok ? before.metrics[key] : undefined;
      const { text, worse } = change(value, was, better);
      return `<tr${worse ? ' class="worse"' : ""}><th scope="row">${esc(name)} <small>${esc(unit)}</small></th>
        <td>${Number.isFinite(was) ? number(+was.toPrecision(4)) : "—"}</td><td>${number(+value.toPrecision(4))}</td>
        <td>${worse ? "Worse " : ""}${text}</td><td class="trend">${trend(window, picked.set, picked.scenario, key)}</td></tr>`;
    }).join("");
    return body ? `<tr class="group"><th scope="rowgroup" colspan="5">${group}</th></tr>${body}` : "";
  }).join("");
  const notes = now.notes?.length ? `<details class="notes"><summary>Log lines (${now.notes.length} kinds)</summary>
    <ul>${now.notes.map((n) => `<li><code>${esc(n)}</code></li>`).join("")}</ul></details>` : "";
  return `<h4>${esc(title)}</h4>
    <div class="scroll" tabindex="0" role="region" aria-label="${esc(title)} metrics">
      <table class="metrics"><thead><tr><th scope="col">Metric</th><th scope="col">Previous run</th><th scope="col">Latest</th>
      <th scope="col">Change</th><th scope="col" class="trend">Last ${window.length} runs${picked.set !== "none"
        ? ` <span class="key"><i class="head"></i>${esc(label(SETS, picked.set))} <i class="base"></i>No mods</span>` : ""}</th></tr></thead>
      <tbody>${rows}</tbody></table>
    </div>${notes}`;
}

async function load() {
  const status = $("history-status");
  let runs = [];
  try {
    const response = await fetch("./perf-history.json", { cache: "no-cache", signal: AbortSignal.timeout(8000) });
    if (!response.ok) throw new Error(String(response.status));
    const feed = await response.json();
    runs = Array.isArray(feed?.runs) ? feed.runs.filter((r) => /^[0-9a-f]{40}$/.test(r?.commit)
      && Number.isFinite(Date.parse(r.date)) && Array.isArray(r.results)) : [];
  } catch {
    status.textContent = "The suite history is unavailable.";
    return;
  }
  if (!runs.length) {
    status.innerHTML = `No suite run published yet. <a href="${repo}/actions/workflows/perf-suite.yml">Benchmark suite runs</a>`;
    return;
  }
  const latest = runs.at(-1);
  const failed = latest.results.filter((r) => !r.ok).length;
  status.innerHTML = `Latest run ${when(latest.date)} on ${commit(latest.commit)}
    ${latest.url ? ` · <a href="${esc(latest.url)}">CI run</a>` : ""} · ${esc(latest.runner.cpu)}, ${latest.runner.cores} threads
    · ${latest.mods.full} mods in the full pack${failed ? ` · <strong class="failed">${failed} failed</strong>` : ""}`;
  const picked = { set: "full", scenario: "suite/idle-player" };
  if (!result(latest, picked.set, picked.scenario)) Object.assign(picked, latest.results[0]);
  const render = () => {
    $("history-overview").innerHTML = overview(latest, runs.at(-2), picked);
    $("history-detail").innerHTML = detail(runs, picked);
  };
  $("history-overview").addEventListener("click", (event) => {
    const cell = event.target.closest("button.cell");
    if (!cell) return;
    picked.set = cell.dataset.set;
    picked.scenario = cell.dataset.scenario;
    render();
    $("history-overview").querySelector('button[aria-pressed="true"]')?.focus();
  });
  render();
}

load();
