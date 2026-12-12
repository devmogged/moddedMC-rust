import { comparisons, escapeText as esc, number, percent, recorded, width } from "./benchmarks.mjs";

const $ = (id) => document.getElementById(id);
const repo = `https://github.com/${window.PROGRESS?.repo || "devmogged/moddedMC-rust"}`;
const archive = window.PROGRESS?.perf ?? [];
const date = (iso) => iso.slice(0, 16).replace("T", " ") + (iso.length > 10 ? " UTC" : "");
function source(url) {
  if (/^https:\/\/github\.com\//.test(url)) return esc(url);
  // The Create notes were archived after the original measurement.
  const ref = url === "docs/ws/create-scale-benchmarks.md" ? "775113bd1f91d048b1f580647cab7483f46c5588" : "main";
  return `${repo}/blob/${ref}/${esc(url)}`;
}
const commit = (sha) => `<a href="${repo}/commit/${sha}"><code>${sha.slice(0, 8)}</code></a>`;

function picker(id, options, render, initial = 0) {
  const select = $(id);
  options.forEach((text, index) => select.add(new Option(text, index)));
  select.parentElement.hidden = options.length <= 1;
  select.onchange = () => render(select.selectedIndex);
  select.selectedIndex = initial;
  render(initial);
}

function showRun(run) {
  const bars = run.metrics.map(({ name, base, head, unit }) => `
    <tr>
      <th scope="row">${esc(name)} <small>${esc(unit)}</small></th>
      <td class="bars" aria-hidden="true"><i style="width:${width(base, head)}%"></i><i style="width:${width(head, base)}%"></i></td>
      <td class="base">${number(base)}</td><td class="head">${number(head)}</td><td>${percent(head, base)}</td>
    </tr>`).join("");
  $("comparison").innerHTML = `
    <h3>${esc(run.name)} <a href="${repo}/pull/${run.pr}">#${run.pr}</a></h3>
    <p>${date(run.date)} · <a href="${source(run.url)}">${run.recorded ? "Recorded PR" : "CI run"}</a>
      ${run.pairs ? ` · ${run.pairs} test pairs` : ""}</p>
    ${run.recorded ? "" : `<p>Base ${commit(run.base)} and tested candidate ${commit(run.sha)}${run.merged ? `. Merged as ${commit(run.merged)}` : ""}.</p>`}
    <div class="scroll" tabindex="0" role="region" aria-label="CI comparison">
      <table><thead><tr><th scope="col">Metric</th><th class="bars" aria-hidden="true">Scale per row</th>
      <th scope="col" class="base">Base</th><th scope="col" class="head">Candidate</th><th scope="col">Change</th></tr></thead>
      <tbody>${bars}</tbody></table>
    </div>
    <p>Change is relative to the base. A dash means the base was zero.
      <a href="${repo}/blob/main/tests/bench/ci-perf-gate.txt">Test scenario</a></p>`;
}

async function loadRuns() {
  $("feed-status").textContent = "Checking for published CI runs…";
  let runs = [];
  let message;
  try {
    const response = await fetch("./perf-latest.json", { cache: "no-cache", signal: AbortSignal.timeout(8000) });
    if (!response.ok) throw new Error(String(response.status));
    const feed = await response.json();
    runs = comparisons(feed);
    message = runs.length ? `Latest published test completed ${date(runs[0].date)}.` : "No completed comparison in the feed.";
  } catch {
    message = "The CI feed is unavailable.";
  }
  if (!runs.length) {
    const fallback = recorded(archive);
    if (fallback) {
      runs.push(fallback);
      message += " Showing a historical recording.";
    } else {
      message += " See the recorded benchmarks below.";
    }
  }
  $("feed-status").textContent = message;
  if (runs.length) picker("run", runs.map((r) => `${date(r.date)}  /  #${r.pr}  /  ${r.name}`), (i) => showRun(runs[i]));
}

// Compare a field only when both runs contain the same row and column labels.
function measurements(b, prev) {
  const rows = b.rows.map((row) => {
    const old = prev?.rows.find((r) => r[0] === row[0]);
    return `<tr><th scope="row">${esc(row[0])}</th>${row.slice(1).map((v, index) => {
      const was = old?.[prev.columns.indexOf(b.columns[index + 1])];
      const delta = Number.isFinite(v) && Number.isFinite(was) && was !== 0
        ? `<small>${percent(v, was)} vs ${esc(prev.date || "previous run")}</small>` : "";
      return `<td>${Number.isFinite(v) ? number(v) : esc(v)}${delta}</td>`;
    }).join("")}</tr>`;
  }).join("");
  return `<article>
    <h4>${esc(b.title)}</h4>
    <p>${esc(b.date || "Undated")} ${b.commit ? ` · <code>${esc(b.commit)}</code>` : ""} · <a href="${source(b.source)}">Measurement source</a></p>
    <p>${esc(b.setup)}</p>
    <div class="scroll" tabindex="0" role="region" aria-label="${esc(b.title)} results">
      <table><thead><tr>${b.columns.map((column) => `<th scope="col">${esc(column)}</th>`).join("")}</tr></thead>
      <tbody>${rows}</tbody></table>
    </div>
    ${b.baseline ? `<p>${esc(b.baseline)}</p>` : ""}
  </article>`;
}

loadRuns();
const groups = new Map();
for (const b of archive) {
  if (!groups.has(b.id)) groups.set(b.id, []);
  groups.get(b.id).unshift(b);
}
const histories = [...groups.values()].sort(([a], [b]) => (b.date ?? "").localeCompare(a.date ?? ""));
if (histories.length) {
  picker("workload", histories.map(([b]) => `${b.title} (${b.date || "undated"})`), (i) => {
    const [latest, ...older] = histories[i];
    $("perf").innerHTML = measurements(latest, older[0]) + older.map((b) =>
      `<details><summary>Earlier run · ${esc(b.date || "Undated")}</summary>${measurements(b)}</details>`).join("");
  }, Math.max(0, histories.findIndex(([b]) => b.id === "explore-view-distance-10")));
} else {
  $("perf").textContent = "No benchmark archive loaded.";
}
