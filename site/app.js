"use strict";
(() => {
  const data = window.PROGRESS;
  const $ = (id) => document.getElementById(id);
  if (!data) {
    $("readings").outerHTML = '<p class="empty">The progress data did not load. Reload the page, or check the Pages workflow.</p>';
    return;
  }
  const repo = `https://github.com/${data.repo}`;
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
  const md = (s) => esc(s).replace(/`([^`]+)`/g, "<code>$1</code>");
  const num = (n) => (n == null ? "–" : Number(n).toLocaleString("en-US"));
  const issue = (n) => (n ? `<a href="${repo}/issues/${n}">#${n}</a>` : "");
  const STATE = { done: "Done", doing: "In progress", todo: "Not started" };
  const COLOR = { done: "var(--s-done)", doing: "var(--s-doing)", todo: "var(--s-todo)" };
  const ORDER = { done: 0, doing: 1, todo: 2 };
  const ago = (iso) => {
    const m = Math.max(0, (Date.now() - Date.parse(iso)) / 60000);
    if (m < 1) return "just now";
    if (m < 60) return `${Math.round(m)} min ago`;
    if (m < 48 * 60) return `${Math.round(m / 60)} h ago`;
    return `${Math.round(m / 1440)} d ago`;
  };
  const day = (iso) => new Date(`${iso}T00:00:00Z`).toLocaleDateString("en-GB", { day: "numeric", month: "short", timeZone: "UTC" });
  const t = data.totals;

  // Top bar
  $("repo-link").href = repo;
  const short = data.commit ? data.commit.slice(0, 7) : "";
  $("stamp").innerHTML = `Updated <time datetime="${data.generated}">${ago(data.generated)}</time>` +
    (data.backlogAsOf ? ` · backlog ${day(data.backlogAsOf)}` : "") +
    (short ? ` · <a class="mono" href="${repo}/commit/${data.commit}">${short}</a>` : "");

  // Readings
  const readings = [
    ["Ports done", `${t.ports.done}<small>of ${t.ports.total}</small>`, "var(--lime)"],
    ["Ports in progress", num(t.ports.doing), "var(--yellow)"],
    ["Issues closed this week", num(t.closed7), "var(--cyan)"],
    ["Test scenarios", `${num(t.scenarios.bot + t.scenarios.client)}<small>${num(t.scenarios.client)} real-client</small>`, "var(--pink)"],
  ];
  $("readings").innerHTML = readings.map(([k, v, c]) => `<div class="reading" style="--c:${c}"><dt>${k}</dt><dd>${v}</dd></div>`).join("");

  // Starburst: a 16-point star with a hard shadow, carrying this week's merge count.
  const star = (cx, cy) => Array.from({ length: 32 }, (_, i) => {
    const r = i % 2 ? 37 : 50;
    const a = (i / 32) * Math.PI * 2 - Math.PI / 2;
    return `${(cx + r * Math.cos(a)).toFixed(2)},${(cy + r * Math.sin(a)).toFixed(2)}`;
  }).join(" ");
  $("burst").innerHTML = `<svg viewBox="-4 -4 112 112" aria-hidden="true"><polygon class="shadow" points="${star(55, 55)}"/><polygon class="fill" points="${star(50, 50)}"/></svg>
    <div><strong>${num(t.merged7)}</strong><span>PRs merged this week</span></div>`;

  // Ledgers
  const sorted = (rows, name) => [...rows].sort((a, b) => ORDER[a.state] - ORDER[b.state] || name(a).localeCompare(name(b)));
  const areaRows = data.areas.flatMap((a) => a.rows);
  const ledger = (title, rows, name, tally) => `
    <div class="ledger">
      <div class="ledger-head">
        <strong>${title}</strong>
        <div class="legend">${["done", "doing", "todo"].map((s) => `<span data-state="${s}" style="--c:${COLOR[s]}"><i></i>${tally[s]} ${STATE[s].toLowerCase()}</span>`).join("")}</div>
      </div>
      <div class="cells">${sorted(rows, name).map((r, i) => `<span class="cell" tabindex="0" style="--c:${COLOR[r.state]};--i:${i}" data-state="${r.state}" data-label="${esc(name(r))} · ${STATE[r.state]}" aria-label="${esc(name(r))}: ${STATE[r.state]}"></span>`).join("")}</div>
    </div>`;
  $("ledgers").innerHTML =
    ledger("Mod ports", data.ports, (r) => r.name, t.ports) +
    ledger("Engine and platform", areaRows, (r) => `${r.id} ${r.name}`, t.areas);
  for (const cells of document.querySelectorAll(".cells")) cells.classList.add("lighting");

  // Now
  const LIMIT = 10;
  const list = (el, items, render, total) => {
    const shown = items.slice(0, LIMIT);
    el.innerHTML = shown.map(render).join("") || '<li class="empty">Nothing right now.</li>';
    if (items.length > LIMIT) {
      const btn = document.createElement("button");
      btn.className = "more";
      btn.type = "button";
      btn.textContent = `Show all ${total ?? items.length}`;
      btn.onclick = () => {
        el.innerHTML = items.map(render).join("");
        btn.remove();
      };
      el.after(btn);
    }
  };
  const doing = [
    ...data.ports.filter((p) => p.state === "doing").map((p) => ({ name: p.name, who: p.who ?? p.owner, issue: p.issue, kind: "Port" })),
    ...areaRows.filter((r) => r.state === "doing").map((r) => ({ name: `${r.id} ${r.name}`, who: r.who, issue: r.issue, kind: "Platform" })),
  ];
  $("doing-count").textContent = doing.length;
  list($("doing"), doing, (d) => `<li style="--c:var(--s-doing)"><span class="dot" data-state="doing"></span><span class="title">${esc(d.name)}</span><span class="meta">${issue(d.issue)}</span>${d.who ? `<span class="sub">${esc(d.who)}</span>` : ""}</li>`);

  $("prs-count").textContent = data.openPrs.length;
  list($("prs"), [...data.openPrs].sort((a, b) => Date.parse(b.updated) - Date.parse(a.updated)), (p) =>
    `<li><span class="num">#${p.number}</span><span class="title"><a href="${repo}/pull/${p.number}">${esc(p.title)}</a></span><span class="meta">${p.draft ? '<span class="tag">draft</span> ' : ""}${ago(p.updated)}</span><span class="sub">${esc(p.author)}</span></li>`);

  // Ports table
  const tbody = $("ports").tBodies[0];
  tbody.innerHTML = sorted(data.ports, (r) => r.name).map((p) => `
    <tr data-state="${p.state}" data-name="${esc(p.name.toLowerCase())}">
      <td>${esc(p.name)}</td>
      <td class="owner">${esc(p.owner)}</td>
      <td class="status"><span class="state" data-state="${p.state}" style="--c:${COLOR[p.state]}"><i></i>${STATE[p.state]} ${issue(p.issue)}</span></td>
      <td class="remaining"><div class="clamp" title="Show all">${md(p.remaining)}</div></td>
    </tr>`).join("");
  tbody.addEventListener("click", (e) => {
    const clamp = e.target.closest(".clamp");
    if (clamp && !e.target.closest("a")) clamp.classList.toggle("open");
  });
  let filter = "all";
  const apply = () => {
    const q = $("port-search").value.trim().toLowerCase();
    let visible = 0;
    for (const row of tbody.rows) {
      const show = (filter === "all" || row.dataset.state === filter) && (!q || row.dataset.name.includes(q));
      row.classList.toggle("hidden", !show);
      visible += show;
    }
    $("ports-empty").hidden = visible > 0;
  };
  $("port-filter").addEventListener("click", (e) => {
    const btn = e.target.closest("button");
    if (!btn) return;
    filter = btn.dataset.state;
    for (const b of $("port-filter").children) b.setAttribute("aria-checked", String(b === btn));
    apply();
  });
  $("port-search").addEventListener("input", apply);

  // Engine and platform
  const CAPTION = ["var(--cyan)", "var(--orange)", "var(--lime)", "var(--violet)", "var(--pink)", "var(--yellow)"];
  $("areas").innerHTML = data.areas.map((a, n) => `
    <div class="area panel">
      <h3 class="caption" style="--c:${CAPTION[n % CAPTION.length]}">${esc(a.title)}<span class="mini">${sorted(a.rows, (r) => r.id).map((r) => `<i data-state="${r.state}" style="--c:${COLOR[r.state]}"></i>`).join("")}</span></h3>
      <ul class="rows">${a.rows.map((r) => `
        <li><span class="id">${esc(r.id)}</span><span class="name">${esc(r.name)}</span><span class="state" data-state="${r.state}" style="--c:${COLOR[r.state]}">${STATE[r.state]}</span><span class="note" title="${esc(r.remaining)}">${md(r.remaining)}</span></li>`).join("")}
      </ul>
    </div>`).join("");

  // Performance: latest run per id, with the change from the run before it.
  const runs = new Map();
  for (const b of data.perf) runs.set(b.id, [...(runs.get(b.id) ?? []), b]);
  const fmt = (v) => (typeof v === "number" ? v.toLocaleString("en-US", { maximumFractionDigits: 3 }) : esc(v));
  $("perf").innerHTML = [...runs.values()].map((history, n) => {
    const b = history.at(-1);
    const prev = history.at(-2);
    const prevRow = (label) => prev?.rows.find((r) => r[0] === label);
    const when = b.date ? day(b.date) : "undated";
    return `<article class="bench panel">
      <h3 class="caption" style="--c:${CAPTION[(n + 1) % CAPTION.length]}">${esc(b.title)}</h3>
      <p class="setup">${when}${b.commit ? ` · <a class="mono" href="${repo}/commit/${esc(b.commit)}">${esc(b.commit.slice(0, 8))}</a>` : ""} · ${esc(b.setup)} · <a href="${repo}/blob/main/${esc(b.source)}">source</a></p>
      <div class="scroll"><table>
        <thead><tr>${b.columns.map((c) => `<th scope="col">${esc(c)}</th>`).join("")}</tr></thead>
        <tbody>${b.rows.map((r) => {
          const old = prevRow(r[0]);
          return `<tr>${r.map((v, i) => {
            const was = old?.[i];
            const delta = i && typeof v === "number" && typeof was === "number" && was !== 0 ? `<span class="delta">${v >= was ? "+" : "−"}${Math.abs(((v - was) / was) * 100).toFixed(1)}% vs ${prev.date ? day(prev.date) : "previous"}</span>` : "";
            return `<td>${fmt(v)}${delta}</td>`;
          }).join("")}</tr>`;
        }).join("")}</tbody>
      </table></div>
      ${b.baseline ? `<p class="baseline">${esc(b.baseline)}</p>` : ""}
    </article>`;
  }).join("") || '<p class="empty">No benchmark results recorded yet.</p>';

  // Activity chart: commits per day on main.
  const days = data.activity;
  const values = days.map((d) => d.commits ?? 0);
  const max = Math.max(1, ...values);
  const step = 10 ** Math.floor(Math.log10(max));
  const top = Math.ceil(max / step) * step;
  const W = 1000, H = 150, gap = 4, bw = (W - gap * (days.length - 1)) / days.length;
  const bars = days.map((d, i) => {
    const h = ((d.commits ?? 0) / top) * (H - 22);
    return `<rect class="b" x="${(i * (bw + gap)).toFixed(1)}" y="${(H - 18 - h).toFixed(1)}" width="${bw.toFixed(1)}" height="${Math.max(h, d.commits ? 1.5 : 0).toFixed(1)}" rx="3"><title>${day(d.day)}: ${num(d.commits)} commits</title></rect>`;
  }).join("");
  const label = (i, anchor) => `<text x="${(i * (bw + gap) + (anchor === "end" ? bw : 0)).toFixed(1)}" y="${H}" text-anchor="${anchor}">${day(days[i].day)}</text>`;
  const total30 = values.reduce((a, b) => a + b, 0);
  $("chart").innerHTML = `<figcaption class="caption" style="--c:var(--yellow)"><span>Commits to main per day</span><span><strong>${num(total30)}</strong> in 30 days · ${num(t.merged30)} PRs merged</span></figcaption>
    <div class="plot"><svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" role="img" aria-label="Commits per day over the last 30 days">
      <line class="grid" x1="0" x2="${W}" y1="${H - 18 - (H - 22)}" y2="${H - 18 - (H - 22)}"/>
      <text x="${W}" y="${H - 18 - (H - 22) - 4}" text-anchor="end">${num(top)}</text>
      ${bars}<line class="base" x1="0" x2="${W}" y1="${H - 18}" y2="${H - 18}"/>${label(0, "start")}${label(days.length - 1, "end")}
    </svg></div>`;

  list($("merged"), data.merged, (p) => `<li><span class="num">#${p.number}</span><span class="title"><a href="${repo}/pull/${p.number}">${esc(p.title)}</a></span><span class="meta">${ago(p.merged)}</span><span class="sub">${esc(p.author)}</span></li>`);
  list($("closed"), data.closedIssues, (i) => `<li><span class="num">#${i.number}</span><span class="title"><a href="${repo}/issues/${i.number}">${esc(i.title)}</a></span><span class="meta">${ago(i.closed)}</span></li>`);
})();
