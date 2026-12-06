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

  // Content coverage per port (scripts/port-progress.py), joined to the backlog rows by name.
  const coverage = new Map((window.COVERAGE?.ports ?? []).map((c) => [c.name, c]));
  const counted = [...coverage.values()].filter((c) => c.total);
  const content = { done: counted.reduce((n, c) => n + c.done, 0), total: counted.reduce((n, c) => n + c.total, 0) };
  const pctOf = (c) => (c?.total ? c.done / c.total : null);
  const pctText = (f) => `${f < 0.995 && f > 0.99 ? "99" : Math.round(f * 100)}%`;

  // Top bar
  $("repo-link").href = repo;
  const short = data.commit ? data.commit.slice(0, 7) : "";
  $("stamp").innerHTML = `Updated <time datetime="${data.generated}">${ago(data.generated)}</time>` +
    (data.backlogAsOf ? ` · backlog ${day(data.backlogAsOf)}` : "") +
    (short ? ` · <a class="mono" href="${repo}/commit/${data.commit}">${short}</a>` : "");

  // Readings
  const readings = [
    content.total
      ? ["Content ported", `${pctText(content.done / content.total)}<small>${num(content.total - content.done)} left</small>`, "var(--yellow)"]
      : ["Ports in progress", num(t.ports.doing), "var(--yellow)"],
    ["Ports done", `${t.ports.done}<small>of ${t.ports.total}</small>`, "var(--lime)"],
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
      <div class="cells">${sorted(rows, name).map((r, i) => {
        const f = pctOf(coverage.get(r.name));
        const label = `${name(r)} · ${STATE[r.state]}${f == null ? "" : ` · ${pctText(f)} content`}`;
        return `<span class="cell${f == null ? "" : " filled"}" tabindex="0" style="--c:${COLOR[r.state]};--i:${i}${f == null ? "" : `;--p:${(f * 100).toFixed(1)}%`}" data-state="${r.state}" data-label="${esc(label)}" aria-label="${esc(label)}"></span>`;
      }).join("")}</div>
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

  // Ports: one row per mod, expanding to what the port still lacks.
  const KIND = { block: "Blocks", item: "Items", entity: "Mobs", recipe: "Recipes" };
  const norm = (s) => String(s ?? "").toLowerCase().replace(/[^a-z0-9]/g, "");
  const EXTRA_SCOPES = { "Create: Enchantment Industry": ["cei"], "Create: Central Kitchen": ["cck"], "Create Crafts & Additions": ["additions"] };
  const scopesOf = (p, c) => new Set([p.name, c?.crate, c?.crate?.replace(/^create-/, ""), ...(EXTRA_SCOPES[p.name] ?? [])].filter(Boolean).map(norm));
  const scopeList = (title) => (title.match(/^\w+\(([^)]+)\)/)?.[1] ?? "").split(",").map(norm);
  const byScope = (rows, scopes) => rows.filter((r) => scopeList(r.title).some((s) => scopes.has(s))).length;
  const SHOW = 60;

  const mods = data.ports.map((p) => {
    const c = coverage.get(p.name);
    const scopes = scopesOf(p, c);
    return {
      ...p,
      c,
      f: pctOf(c),
      left: c?.total ? c.total - c.done : 0,
      open: byScope(data.openPrs, scopes),
      week: byScope(data.mergedWeek ?? [], scopes),
      haystack: `${p.name} ${p.owner} ${(c?.missing ?? []).map((m) => m[1]).join(" ")}`.toLowerCase(),
    };
  });

  const meter = (done, total, state) => `<span class="meter" style="--c:${COLOR[state]};--p:${((done / total) * 100).toFixed(1)}%" data-state="${state}"><i></i></span>`;
  const chips = (names, kind, all) => names.slice(0, all ? undefined : SHOW).map((n) => `<code data-kind="${kind}">${esc(n)}</code>`).join("");
  const detail = (m) => {
    const c = m.c;
    const groups = Object.entries(c?.kinds ?? {});
    const missing = groups.map(([kind]) => [kind, c.missing.filter((x) => x[0] === kind).map((x) => x[1])]).filter(([, names]) => names.length);
    const source = c?.private
      ? `<p class="note">Private code. Measured ${esc(day(c.measured))} from <code>${esc(c.branch)}</code> at <code>${esc(c.commit)}</code>.</p>`
      : !c?.slug && c ? '<p class="note">Not on Modrinth, so its content is not counted.</p>' : "";
    const links = [
      m.issue && `<a href="${repo}/issues/${m.issue}">Issue #${m.issue}</a>`,
      c?.slug && `<a href="https://modrinth.com/mod/${esc(c.slug)}">Release${c.version ? ` ${esc(c.version)}` : ""}</a>`,
      c?.crate && !c.private && `<a href="${repo}/tree/main/mods/${esc(c.crate)}">mods/${esc(c.crate)}</a>`,
      `<a href="${repo}/pulls?q=${encodeURIComponent(`is:pr ${m.name}`)}">Pull requests</a>`,
    ].filter(Boolean).join("");
    return `<div class="detail-inner">
      ${groups.length ? `<dl class="kinds">${groups.map(([kind, [d, n]]) => `<div><dt>${KIND[kind] ?? esc(kind)}</dt><dd>${meter(d, n, m.state)}<span class="mono">${num(d)} / ${num(n)}</span></dd></div>`).join("")}</dl>` : ""}
      ${m.remaining ? `<div class="remains"><h4>What remains</h4><p>${md(m.remaining)}</p></div>` : ""}
      ${missing.map(([kind, names]) => `<div class="missing" data-kind="${kind}">
        <h4>Missing ${(KIND[kind] ?? kind).toLowerCase()} <span class="count">${num(names.length)}</span></h4>
        <div class="chips">${chips(names, kind, false)}</div>
        ${names.length > SHOW ? `<button type="button" class="chip-more" data-kind="${kind}">Show all ${num(names.length)}</button>` : ""}
      </div>`).join("")}
      ${source}
      <p class="links">${links}</p>
    </div>`;
  };
  const row = (m, i) => {
    const c = m.c;
    const content = c?.total
      ? `${meter(c.done, c.total, m.state)}<span class="figure"><strong>${pctText(m.f)}</strong> <span class="mono">${num(c.done)} / ${num(c.total)}</span>${m.left ? `<span class="left">${num(m.left)} left</span>` : ""}</span>`
      : `<span class="figure muted">${c && !c.slug ? "Not counted" : c ? "Nothing to count" : "No data"}</span>`;
    const tests = c ? c.scenarios.bot + c.scenarios.client : 0;
    return `<li class="mod" data-state="${m.state}" data-name="${esc(m.name)}" style="--i:${i}">
      <button type="button" class="mod-row" aria-expanded="false" aria-controls="mod-${i}">
        <span class="mod-name"><strong>${esc(m.name)}</strong>${c?.private ? '<span class="tag">private</span>' : ""}<span class="owner">${esc(m.owner)}</span></span>
        <span class="state" data-state="${m.state}" style="--c:${COLOR[m.state]}">${STATE[m.state]}</span>
        <span class="content">${content}</span>
        <span class="num-col mono" title="${c ? `${c.scenarios.bot} bot, ${c.scenarios.client} real-client` : ""}">${num(tests)}</span>
        <span class="num-col mono" title="${m.open} open, ${m.week} merged in 7 days">${m.open ? `${m.open} open` : ""}${m.open && m.week ? "<br>" : ""}${m.week ? `${m.week} this wk` : m.open ? "" : "–"}</span>
        <svg class="chev" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
      </button>
      <div class="detail" id="mod-${i}" role="region" aria-label="${esc(m.name)} details"><div>${detail(m)}</div></div>
    </li>`;
  };

  const list_ = $("ports");
  const SORT = {
    left: (a, b) => b.left - a.left || (a.f ?? 1) - (b.f ?? 1) || a.name.localeCompare(b.name),
    pct: (a, b) => (a.f ?? 2) - (b.f ?? 2) || b.left - a.left || a.name.localeCompare(b.name),
    name: (a, b) => a.name.localeCompare(b.name),
  };
  let filter = "all";
  let sort = "left";
  const render = () => {
    const q = $("port-search").value.trim().toLowerCase();
    const shown = [...mods].sort(SORT[sort]).filter((m) => (filter === "all" || m.state === filter) && (!q || m.haystack.includes(q)));
    list_.innerHTML = shown.map(row).join("");
    $("ports-empty").hidden = shown.length > 0;
    // A search that only matches missing ids opens those mods, so the hit is visible.
    if (q) for (const li of list_.children) {
      const m = mods.find((x) => x.name === li.dataset.name);
      if (!m.name.toLowerCase().includes(q) && !m.owner.toLowerCase().includes(q)) toggle(li, true);
    }
  };
  const toggle = (li, open) => {
    const btn = li.querySelector(".mod-row");
    btn.setAttribute("aria-expanded", String(open));
    li.classList.toggle("open", open);
  };
  list_.addEventListener("click", (e) => {
    const more = e.target.closest(".chip-more");
    if (more) {
      const m = mods.find((x) => x.name === more.closest(".mod").dataset.name);
      const names = m.c.missing.filter((x) => x[0] === more.dataset.kind).map((x) => x[1]);
      more.previousElementSibling.innerHTML = chips(names, more.dataset.kind, true);
      more.remove();
      return;
    }
    const btn = e.target.closest(".mod-row");
    if (btn) toggle(btn.parentElement, btn.getAttribute("aria-expanded") !== "true");
  });
  const radio = (group, key, set) => $(group).addEventListener("click", (e) => {
    const btn = e.target.closest("button");
    if (!btn) return;
    set(btn.dataset[key]);
    for (const b of $(group).children) b.setAttribute("aria-checked", String(b === btn));
    render();
  });
  radio("port-filter", "state", (v) => (filter = v));
  radio("port-sort", "sort", (v) => (sort = v));
  $("port-search").addEventListener("input", render);
  render();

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
