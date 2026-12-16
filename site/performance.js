import {
  escapeText as esc, change, defaultWorkload, differentEndCounts, display, failures, metricRows, packs, subjects, suites, workloads,
} from "./benchmarks.mjs";

const $ = (id) => document.getElementById(id);
const data = window.PROGRESS ?? {};
const repo = `https://github.com/${data.repo || "devmogged/moddedMC-rust"}`;
const commit = (sha) => `<a href="${repo}/commit/${sha}"><code>${sha.slice(0, 8)}</code></a>`;
const names = { java: "Java", main: "Latest main", previous: "10 perf merges ago" };
const modName = (id) => (window.COVERAGE?.ports ?? []).filter((p) => p.crate === id)
  .map((p) => p.name).join(" + ") || id.replaceAll("-", " ").replace(/\b\w/g, (c) => c.toUpperCase());
function measured(run) {
  const start = new Date(run.date).toISOString();
  const end = run.ten_player_at ?? run.followup_at;
  if (end) return `${start.slice(0, 10)} to ${new Date(end).toISOString().slice(0, 10)} UTC`;
  return start.slice(0, 16).replace("T", " ") + " UTC";
}

function changeCell(item) {
  const result = change(item);
  if (!result) return '<td class="missing">—</td>';
  const { percent, amount, delta } = result;
  const lower = /^(boot_|tick_|cpu_|join_|steady_|peak_|wire_|storage_|bytes_per_chunk)/.test(item.key);
  const tone = lower && delta ? (delta < 0 ? "less" : "increase") : "";
  const detail = percent && delta ? `<small>${esc(amount)}</small>` : "";
  return `<td class="change ${tone}">${esc(percent ?? amount)}${detail}</td>`;
}

function table(choice) {
  const { run } = choice;
  const rows = metricRows(choice);
  let group;
  const body = rows.map((item) => {
    const first = group !== item.group;
    group = item.group;
    const heading = first ? `<tr class="band"><th colspan="5">${group}</th></tr>` : "";
    const values = item.values.map((v, i) => `<td class="${subjects[i]}${v === null ? " missing" : ""}">${esc(display(v, item.key))}</td>`).join("");
    return `${heading}<tr class="reading"><th scope="row">${esc(item.label)}</th>${values}${changeCell(item)}</tr>`;
  }).join("");
  return `<table class="compare" aria-label="Server performance for ${esc(choice.title)}">
    <thead><tr><th scope="col">Metric</th>
    <th scope="col" class="java">Java<small>Vanilla ${esc(run.java_version)}</small></th>
    <th scope="col" class="main">Latest main<small>${commit(run.commit)}</small></th>
    <th scope="col" class="previous">10 perf merges ago<small>${commit(run.reference.commit)}</small></th>
    <th scope="col">Change<small>vs 10 merges ago</small></th></tr></thead>
    <tbody>${body}</tbody></table>`;
}

function explanation(choice) {
  const { run, entries, startup, group } = choice;
  const notes = [];
  if (group === "full") {
    notes.push(run.mods.full === run.previous_mod_count
      ? `The full pack requires all ${run.mods.full} mods.`
      : `Main requires ${run.mods.full} mods and the earlier build requires ${run.previous_mod_count}.`);
    notes.push("Java runs without mods.");
  }
  if (group === "create" || group === "mods") {
    const deps = [...new Set(entries.flatMap((r) => r?.mods?.slice(1) ?? []))];
    notes.push(deps.length ? `Also loaded ${deps.map(modName).join(", ")}.` : "");
    notes.push(entries[0] ? "Java runs the same workload without mods."
      : "Vanilla Java cannot run this Create machine. Its startup times are shown without mods.");
  }
  if (differentEndCounts(choice)) notes.push("The servers finished with different entity counts. Check ticks per second and final counts before comparing times.");
  const problems = failures([...new Set([...startup, ...entries].filter(Boolean))]);
  const errors = problems.map((m) => {
    const who = m.roles.length === 2 && !m.roles.includes("java") ? "Both Rust builds" : m.roles.map((s) => names[s]).join(" and ");
    const reason = m.text.includes("Registration failed for quark.") ? ` <a href="${repo}/issues/3645">Quark registration details</a>` : "";
    return `<p class="excluded">${esc(who)} · ${esc(m.names.join(", "))} excluded. ${esc(m.text)}${reason}</p>`;
  }).join("");
  return (notes.length ? `<p class="reading-guide">${esc(notes.filter(Boolean).join(" "))}</p>` : "") + errors;
}

function method(choice) {
  const { run, startup, entries } = choice;
  const { runner, settings, reference } = run;
  const links = reference.merges.map((m) => `<a href="${repo}/pull/${m.pr}">#${m.pr}</a>`).join(" · ");
  const source = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/actions\/runs\/\d+$/.test(run.url)
    ? `<a href="${esc(run.url)}">CI run</a>` : `<a href="${repo}/blob/main/docs/perf/BASELINE.md#three-way-comparison">Windows run</a>`;
  const trials = startup.flatMap((entry, i) => entry?.boot_pairs ? [`<li>${names[subjects[i]]} · ${entry.boot_pairs.map((p) =>
    esc(display(p.boot_fresh_s, "boot_fresh_s")) + " / " + esc(display(p.boot_restart_s, "boot_restart_s"))).join(" · ")}</li>`] : []);
  return `<details class="method"><summary>How we measured this</summary>
    <p>${source} · ${measured(run)} · ${esc(runner.cpu)}, ${esc(runner.cores)} threads · seed ${esc(settings.seed)} · view distance ${esc(settings.view_distance)} · simulation distance ${esc(settings.simulation_distance)}</p>
    <p>Starting at ${commit(run.commit)}, we followed main back through ten merged PRs labelled <code>perf</code>.
    The earlier build is ${commit(reference.commit)}, just before the oldest of those ten merges.</p>
    <p class="merge-list">${links}</p>
    <p>Change is (main − earlier main) ÷ earlier main, shown as a percentage. A minus sign means a decrease. CPU use also shows the difference in percentage points (pp). A zero starting value has no percentage. A dash means no valid measurement.</p>
    <p>Fresh start measures launch to ready with a new world. Restart reuses that world and its caches. Startup is measured separately for each mod setup. Gameplay lasts the same number of seconds on each server. A server needs to finish a tick within 50 ms to sustain 20 ticks per second.</p>
    ${trials.length ? `<p>Startup uses the median for servers with repeated trials. Each pair below is fresh start / restart.</p><ul>${trials.join("")}</ul>` : ""}
    ${entries.some((r) => r?.metrics?.timed_ticks) ? "<p>For this full-pack test, Rust reported individual ticks. We used batches of 100 or the available ticks if fewer than 100 completed.</p>" : ""}
    <p>Steady memory is the median resident memory across the last 60 samples. Peak memory includes startup. Tick percentiles are medians across samples.</p>
    <p><a href="${repo}/blob/main/docs/perf/BASELINE.md">Method and earlier benchmarks</a> · <a href="${repo}/blob/main/docs/perf.json">Recorded data</a> · <a href="${repo}/blob/perf-history/history.jsonl">CI history</a> · <a href="perf-latest.json">PR check data</a></p>
  </details>`;
}

async function load() {
  let feed;
  try {
    const response = await fetch("./perf-history.json", { cache: "no-cache", signal: AbortSignal.timeout(5000) });
    if (response.ok) feed = await response.json();
  } catch { /* Use the verified measurements bundled with the site. */ }
  const options = workloads(suites(feed, data.perfSuites));
  const picker = $("workload");
  if (!options.length) {
    $("perf-status").innerHTML = `No three-way measurements loaded. <a href="${repo}/blob/main/docs/perf/BASELINE.md">See recorded results</a>.`;
    return;
  }
  for (const [key, label] of Object.entries(packs)) {
    const items = options.filter((o) => o.group === key);
    if (!items.length) continue;
    const group = document.createElement("optgroup");
    group.label = label;
    if (key === "mods") items.sort((a, b) => modName(a.label).localeCompare(modName(b.label)));
    for (const item of items) {
      item.title = key === "mods" ? modName(item.label) + " · 1 idle player" : label + " · " + item.label;
      group.append(new Option(item.title, item.id));
    }
    picker.append(group);
  }
  function render() {
    const choice = options.find((o) => o.id === picker.value);
    const { run } = choice;
    $("perf-status").textContent = `Measured ${measured(run)}. Change compares main with the build before the last 10 merged PRs labelled “perf”.`;
    $("perf").innerHTML = explanation(choice) + table(choice) + method(choice);
  }
  picker.value = defaultWorkload(options).id;
  picker.onchange = render;
  $("workload-picker").hidden = options.length < 2;
  render();
}

load();
