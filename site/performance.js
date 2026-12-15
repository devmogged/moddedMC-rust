import { comparisons, escapeText as esc, number, percent, recorded } from "./benchmarks.mjs";
import { availableMetrics, availablePacks, detailRows, display, failures, hasComparison, metrics, packs, rowsFor, subjects, suites } from "./comparison.mjs";

const $ = (id) => document.getElementById(id);
const data = window.PROGRESS ?? {};
const repo = `https://github.com/${data.repo || "devmogged/moddedMC-rust"}`;
const date = (iso) => new Date(iso).toISOString().slice(0, 16).replace("T", " ") + " UTC";
const commit = (sha) => `<a href="${repo}/commit/${sha}"><code>${sha.slice(0, 8)}</code></a>`;
const linkPR = (n) => `<a href="${repo}/pull/${n}">#${n}</a>`;
const numberCell = (v) => Number.isFinite(v) ? number(v) : esc(v);
const options = [];
let current, pack = "none";
const roles = { java: "Java", main: "Main", previous: "10 perf merges ago" };
const modName = (id) => (window.COVERAGE?.ports ?? []).filter((p) => p.crate === id)
  .map((p) => p.name).join(" + ") || id.replaceAll("-", " ").replace(/\b\w/g, (c) => c.toUpperCase());

function source(path) {
  if (/^https:\/\/github\.com\//.test(path)) return esc(path);
  const removed = ["docs/STATUS.md", "docs/ws/create-scale-benchmarks.md"];
  const ref = removed.includes(path) ? "775113bd1f91d048b1f580647cab7483f46c5588" : "main";
  return `${repo}/blob/${ref}/${esc(path)}`;
}

function columns(run) {
  const latest = current.latest ? "Latest tested main" : "Measured main";
  return `<thead><tr><th scope="col">${pack === "mods" ? "Mod" : "Workload"}</th>
    <th scope="col" class="java">Java ${esc(run.java_version)}<small>${run.reference ? "Vanilla" : "Not recorded"}</small></th>
    <th scope="col" class="main">${latest}<small>${commit(run.commit)}</small></th>
    <th scope="col" class="previous">10 perf merges ago<small>${run.reference ? commit(run.reference.commit) : "Not recorded"}</small></th>
    </tr></thead>`;
}

function cells(item) {
  const relative = $("relative").value;
  const baseline = item.values[subjects.indexOf(relative)];
  const max = Math.max(...item.values.filter(Number.isFinite));
  return item.values.map((v, index) => {
    const role = subjects[index];
    if (!Number.isFinite(v)) return `<td class="${role} missing">—<span class="sr"> No valid measurement</span></td>`;
    const delta = role === "main" && baseline > 0
      ? `<small>${percent(v, baseline)} vs ${relative === "java" ? "Java" : "10 merges ago"}</small>` : "";
    const bar = max > 0 ? `<span aria-hidden="true" class="scale"><i style="width:${100 * v / max}%"></i></span>` : "";
    return `<td class="${role}">${esc(display(v, item.key))}${delta}${bar}</td>`;
  }).join("");
}

function table(run, rows) {
  let previousGroup;
  const body = rows.map((item, i) => {
    const group = item.group !== previousGroup
      ? `<tr class="band"><th colspan="4">${esc(item.group)}</th></tr>` : "";
    previousGroup = item.group;
    const details = detailRows(item);
    const notes = item.entries.flatMap((entry, j) => (entry?.notes || []).map((note) =>
      `<li><strong>${roles[subjects[j]]}</strong> ${esc(note)}</li>`));
    const extra = details.map((d) => `<tr><th scope="row">${esc(d.label)}</th>${cells(d)}</tr>`).join("");
    const deps = [...new Set(item.entries.flatMap((r) => r?.mods?.slice(1) ?? []))];
    const title = pack === "mods" ? modName(item.id.replace(/^mod\//, "")) : item.label;
    const label = esc(title) + (deps.length ? `<small>with ${esc(deps.map(modName).join(", "))}</small>` : "");
    const info = notes.length ? `<tr><td colspan="4"><details><summary>Log messages</summary><ul>${notes.join("")}</ul></details></td></tr>` : "";
    const toggle = extra || info ? `<button type="button" aria-expanded="false" aria-controls="readings-${i}">${label}</button>` : label;
    return `<tbody>${group}<tr class="workload"><th scope="row">${toggle}</th>${cells(item)}</tr></tbody>
      <tbody class="more-metrics" id="readings-${i}" hidden>${extra}${info}</tbody>`;
  }).join("");
  return `<table class="compare" aria-label="${esc(packs[pack])} performance">${columns(run)}${body}</table>`;
}

function problems(run) {
  const messages = failures(run, pack);
  if (!messages.length) return "";
  const valid = current.runs.find((other) => other !== run && other.reference && other.results.some((r) =>
    r.subject === "main" && r.set === pack && r.ok));
  const alternative = valid && pack === "full"
    ? `<button type="button" id="valid-run" data-index="${options.findIndex((o) => o.run === valid)}">View full pack on ${esc(valid.commit.slice(0, 8))}</button>` : "";
  return `<aside class="excluded">${messages.map(({ role, names, text }) => {
    // These two archived logs predate the runner recording the failed mod by name.
    const known = ["49545091048", "49406960988"].some((id) => run.url === `${repo}/actions/runs/${id}`)
      && text === "Only 32 of 33 mods loaded.";
    const reason = known ? ` <a href="${repo}/issues/3645">Quark failed to register on Linux</a> (invalid definition).`
      : text.includes("Registration failed for quark.") ? ` <a href="${repo}/issues/3645">Quark investigation</a>` : "";
    return `<p><strong>${roles[role]} · ${names.length} ${names.length === 1 ? "test" : "tests"} excluded.</strong>
      ${esc(text)}${reason}</p><details><summary>Which tests?</summary>${esc(names.join(", "))}</details>`;
  }).join("")}${alternative}</aside>`;
}

function method(run) {
  const { runner, settings, reference } = run;
  const hardware = runner ? `${esc(runner.cpu)} · ${esc(runner.cores)} threads${runner.os ? " · " + esc(runner.os) : ""}` : "";
  const config = settings ? `Seed ${esc(settings.seed)}, view distance ${esc(settings.view_distance)} and simulation distance ${esc(settings.simulation_distance)}.` : "";
  const testLink = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/actions\/runs\/\d+$/.test(run.url)
    ? `<a href="${esc(run.url)}">CI run</a>` : `<a href="${repo}/blob/main/docs/perf/BASELINE.md">Measurement notes</a>`;
  const previous = reference ? `<p>Starting at ${commit(run.commit)}, we counted the last ten pull requests labelled
    <code>perf</code> that merged into main. The earlier server is ${commit(reference.commit)}, just before the oldest of those merges.</p>
    <p class="merge-list">${reference.merges.map((m) => linkPR(m.pr)).join(" · ")}</p>` : "";
  const changes = current.latest && data.commit && data.commit !== run.commit
    ? ` <a href="${repo}/compare/${run.commit}...main">Changes since this test</a>` : "";
  return `<details class="method"><summary>Test setup${reference ? " and the 10 merged PRs" : ""}</summary>
    <p>${date(run.date)} · ${hardware} · ${testLink}${changes}</p><p>${config} The full pack included ${esc(run.mods?.full)} mods on main${reference ? ` and ${esc(run.previous_mod_count)} on the earlier build` : ""}.</p>
    ${previous}
    <p>A fresh start creates a world. A restart reuses that world and its caches. Both time the process from launch until the server reports ready.</p>
    <p>At 20 ticks per second the server has 50 ms for each tick. Tick percentiles summarize short samples within the test.
    Steady memory is the median resident memory over the last 60 samples. CPU use is a share of one core, so two busy cores can reach 200%. CPU time adds up the seconds spent on all cores during the measurement window.</p>
    <p>When enabled, change means (main − reference) divided by the selected reference. A zero or missing reference has no percentage.
    <a href="${repo}/blob/main/docs/perf/BASELINE.md">Method and limitations</a> · <a href="${repo}/blob/main/docs/perf.json">Recorded results</a> ·
    <a href="${repo}/blob/perf-history/history.jsonl">CI history</a></p></details>`;
}

function renderSuite() {
  const { run } = current;
  const metric = $("metric").value;
  const rows = rowsFor(run, pack, metric);
  if (pack === "mods") rows.sort((a, b) => modName(a.label).localeCompare(modName(b.label)));
  const legacy = !run.reference;
  const count = run.mods?.full;
  const description = pack === "none" ? "All servers run without mods."
    : pack === "full" ? `The test requires all ${count} mods on main${count !== run.previous_mod_count ? ` and ${run.previous_mod_count} on the earlier build` : ""}. Java stays unmodded.`
    : pack === "create" ? "The Rust builds run Create. Vanilla Java cannot run the machines."
    : "Each Rust mod runs with its required dependencies. Java runs the same test without mods.";
  const tip = metric === "cpu_pct_of_core" ? "100% uses one CPU core." : metric === "tps" ? "The target is 20 ticks per second."
    : !metric ? "Shorter times are better. Each tick has a 50 ms budget." : "";
  const visible = rows.some((r) => r.values.slice(1).some(Number.isFinite));
  $("perf-status").textContent = legacy ? "This older run measured a single Rust build. No Java or ten-merge results were recorded."
    : `${description} ${visible ? tip : ""}`;
  $("perf").innerHTML = problems(run) + (visible ? table(run, rows) +
    `<p class="reading-guide">Select a workload for its other measurements. Bars share a scale within each row. A dash means no valid reading.</p>`
    : `<p class="no-data">No valid Rust measurements for this selection.</p>`) + method(run);
}

function setPack(next) {
  const { run } = current;
  pack = next;
  for (const button of $("packs").children) button.setAttribute("aria-pressed", String(button.dataset.pack === pack));
  const keys = availableMetrics(run, pack);
  const prev = $("metric").value;
  const summary = pack === "mods" ? [] : [new Option("Overview", "")];
  $("metric").replaceChildren(...summary, ...keys.map((key) => new Option(metrics[key][0], key)));
  $("metric").value = keys.includes(prev) ? prev : pack !== "mods" ? "" : keys.includes("tick_mean_ms") ? "tick_mean_ms" : keys[0] ?? "";
  $("metric").parentElement.hidden = !keys.length;
  $("relative").parentElement.hidden = !run.reference || !keys.length;
  if (!run.reference) $("relative").value = "";
  renderSuite();
}

function showArchive(b) {
  $("perf-status").textContent = "Recorded benchmark · The original test setup and units are preserved.";
  const headings = b.columns.map((v) => `<th scope="col">${esc(v)}</th>`).join("");
  const body = b.rows.map(([label, ...values]) => `<tr><th scope="row">${esc(label)}</th>
    ${values.map((v) => `<td>${numberCell(v)}</td>`).join("")}</tr>`).join("");
  $("perf").innerHTML = `<article><h3>${esc(b.title)}</h3>
    <p>${esc(b.date || "Undated")} ${b.commit ? ` · <code>${esc(b.commit)}</code>` : ""} · <a href="${source(b.source)}">Source</a></p>
    <p>${esc(b.setup)}</p><div class="scroll" tabindex="0" role="region" aria-label="Recorded results">
    <table><thead><tr>${headings}</tr></thead><tbody>${body}</tbody></table></div>
    ${b.baseline ? `<p>${esc(b.baseline)}</p>` : ""}</article>`;
}

function showPull(r) {
  $("perf-status").textContent = "This check compared two Rust builds on the same runner. It did not test Java.";
  const rows = r.metrics.map(({ name, base, head, unit }) => `<tr><th scope="row">${esc(name)} <small>${esc(unit)}</small></th>
    <td>${number(base)}</td><td>${number(head)}</td><td>${percent(head, base)}</td></tr>`).join("");
  $("perf").innerHTML = `<article><h3>${esc(r.name)} ${linkPR(r.pr)}</h3>
    <p>${r.recorded ? `${esc(r.date)} · <a href="${source(r.url)}">Recorded PR</a>`
      : `${date(r.date)} · <a href="${esc(r.url)}">CI run</a> · ${esc(r.pairs)} pairs · Before ${commit(r.base)} · Tested ${commit(r.sha)}`}</p>
    <div class="scroll" role="region" aria-label="Pull request measurements" tabindex="0"><table><thead>
    <tr><th scope="col">Metric</th><th scope="col">Before PR</th><th scope="col">With PR</th><th scope="col">Change vs before</th></tr></thead>
    <tbody>${rows}</tbody></table></div></article>`;
}

function selectRun() {
  current = options[$("run").selectedIndex];
  $("perf-tools").hidden = !current.run;
  if (current.archive) return showArchive(current.archive);
  if (current.pull) return showPull(current.pull);
  const sets = availablePacks(current.run);
  $("packs").innerHTML = sets.map((key) => `<button type="button" data-pack="${key}">${packs[key]}</button>`).join("");
  // Daily suites can omit individual mods. Offer the dated run without mixing its readings into this one.
  if (current.latest && !sets.includes("mods")) {
    const index = options.findIndex((o) => o.run?.reference && availablePacks(o.run).includes("mods"));
    if (index >= 0) {
      const button = document.createElement("button");
      button.type = "button";
      button.dataset.pack = "mods";
      button.dataset.run = index;
      button.textContent = `By mod · ${options[index].run.date.slice(0, 10)}`;
      $("packs").append(button);
    }
  }
  setPack(sets.includes(pack) ? pack : sets[0]);
}

function addGroup(label, items) {
  if (!items.length) return;
  const group = document.createElement("optgroup");
  group.label = label;
  for (const item of items) group.append(new Option(item.label, options.push(item) - 1));
  $("run").append(group);
}

async function feed(path) {
  try {
    const response = await fetch(path, { cache: "no-cache", signal: AbortSignal.timeout(8000) });
    if (response.ok) return await response.json();
  } catch { /* The checked-in measurements remain available offline. */ }
}

async function load() {
  const [history, pulls] = await Promise.all([feed("./perf-history.json"), feed("./perf-latest.json")]);
  const runs = suites(history, data.perfSuites);
  const full = runs.filter(hasComparison);
  const entries = (list) => list.map((run) => ({
    run, runs, latest: run === full[0],
    label: `${run === full[0] ? "Latest · " : ""}${date(run.date)} · ${run.commit.slice(0, 8)}`,
  }));
  addGroup("Java and both Rust builds", entries(full));
  addGroup("Incomplete comparisons", entries(runs.filter((r) => r.reference && !full.includes(r))));
  addGroup("Earlier single-build suites", entries(runs.filter((r) => !r.reference)));
  const past = [...(data.perf ?? [])].reverse().sort((a, b) => (b.date ?? "").localeCompare(a.date ?? ""));
  const labels = past.map((b) => `${b.title} · ${b.date || "undated"}${b.commit ? " · " + b.commit.slice(0, 9) : ""}`);
  addGroup("Recorded benchmarks", past.map((archive, i) => {
    const copies = labels.filter((label) => label === labels[i]).length;
    const order = labels.slice(i).filter((label) => label === labels[i]).length;
    return { archive, label: labels[i] + (copies > 1 ? ` · Run ${order}` : "") };
  }));
  const checks = comparisons(pulls);
  if (!checks.length) {
    const fallback = recorded(data.perf ?? []);
    if (fallback) checks.push(fallback);
  }
  addGroup("Pull request checks · Rust only", checks.map((pull) => ({
    pull, label: `#${pull.pr} · ${pull.name} · ${date(pull.date)}`,
  })));
  if (!options.length) {
    $("perf-status").innerHTML = `No measurements loaded. <a href="${repo}/blob/main/docs/perf/BASELINE.md">See the benchmark notes</a>.`;
    return;
  }
  $("run-picker").hidden = options.length < 2;
  $("run").onchange = selectRun;
  $("packs").onclick = (e) => {
    const button = e.target.closest("button[data-pack]");
    if (!button) return;
    if (button.dataset.run) {
      $("run").selectedIndex = Number(button.dataset.run);
      pack = button.dataset.pack;
      selectRun();
      $("packs").querySelector('[aria-pressed="true"]').focus();
    } else setPack(button.dataset.pack);
  };
  $("metric").onchange = $("relative").onchange = renderSuite;
  $("perf").onclick = (e) => {
    const button = e.target.closest("button");
    if (button?.id === "valid-run") {
      $("run").selectedIndex = Number(button.dataset.index);
      selectRun();
      $("run").focus();
    } else if (button?.hasAttribute("aria-controls")) {
      const detail = $(button.getAttribute("aria-controls"));
      detail.hidden = !detail.hidden;
      button.setAttribute("aria-expanded", String(!detail.hidden));
    }
  };
  selectRun();
}

load();
