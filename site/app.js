"use strict";
(() => {
  const $ = (id) => document.getElementById(id);
  const openGuide = () => {
    const id = location.hash.slice(1);
    if (["host", "join"].includes(id)) {
      $(id).open = true;
      $(id).querySelector("summary").focus({ preventScroll: true });
    }
  };
  $("host").open = matchMedia("(min-width: 850px)").matches;
  window.addEventListener("hashchange", openGuide);
  document.querySelectorAll(".actions a").forEach((a) => a.addEventListener("click", () => {
    $(a.hash.slice(1)).open = true;
  }));
  openGuide();
  const watch = $("watch");
  const showcase = $("showcase");
  const video = showcase.querySelector("video");
  if (showcase.showModal) {
    watch.addEventListener("click", (event) => {
      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      event.preventDefault();
      showcase.showModal();
      if (!video.src) video.src = watch.href;
      video.play().catch(() => { /* Native playback controls remain available. */ });
    });
    showcase.addEventListener("close", () => video.pause());
  }
  const data = window.PROGRESS;
  if (!data) return;
  $("missing-data").hidden = true;
  $("explorer").hidden = $("lists").hidden = $("areas-h").hidden = false;
  const repo = `https://github.com/${data.repo}`;
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
  const md = (s) => esc(s).replace(/`([^`]+)`/g, "<code>$1</code>");
  const num = (n) => (n == null ? "–" : Number(n).toLocaleString("en-US"));
  const issue = (n) => (n ? `<a href="${repo}/issues/${n}">#${n}</a>` : "");
  const STATE = { done: "Done", doing: "In progress", todo: "Not started" };
  const ago = (iso) => {
    const m = Math.max(0, (Date.now() - Date.parse(iso)) / 60000);
    if (m < 1) return "just now";
    if (m < 60) return `${Math.round(m)} min ago`;
    if (m < 48 * 60) return `${Math.round(m / 60)} h ago`;
    return `${Math.round(m / 1440)} d ago`;
  };
  const day = (iso) => new Date(`${iso}T00:00:00Z`).toLocaleDateString("en-GB", { day: "numeric", month: "short", timeZone: "UTC" });
  const t = data.totals;
  const coverage = new Map((window.COVERAGE?.ports ?? []).map((c) => [c.name, c]));
  const pctOf = (c) => c?.total ? c.done / c.total : null;
  const pctText = (f) => `${f < 1 ? Math.min(99, Math.round(f * 100)) : 100}%`;
  const stamp = new Date(data.generated).toISOString().slice(0, 16).replace("T", " ");
  $("stamp").innerHTML = `Built ${stamp} UTC${data.commit ? ` · <a href="${repo}/commit/${esc(data.commit)}">${esc(data.commit.slice(0, 7))}</a>` : ""}
    · <a href="${repo}/blob/main/docs/BACKLOG.md">Backlog${data.backlogAsOf ? " " + esc(data.backlogAsOf) : ""}</a>`;
  $("weekly").textContent = `Last 7 days · ${num(t.merged7)} PRs merged · ${num(t.closed7)} issues closed`;
  const areaRows = data.areas.flatMap((a) => a.rows);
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
      state: c?.state ?? p.state,
      c,
      f: pctOf(c),
      left: c?.total ? c.total - c.done : 0,
      open: t.openPrs == null ? null : byScope(data.openPrs, scopes),
      week: t.merged7 == null ? null : byScope(data.mergedWeek ?? [], scopes),
      haystack: `${p.name} ${p.owner} ${(c?.missing ?? []).map((m) => m[1]).join(" ")}`.toLowerCase(),
    };
  });
  const total = (key) => {
    const available = mods.map((m) => key === "content" ? m.c : m.c?.mechanics).filter((c) => c?.total);
    const items = key === "content"
      ? available.filter((c) => ["registry-catalog", "recipe-files"].includes(c.content_basis))
      : available;
    const sum = (k) => items.reduce((n, c) => n + c[k], 0);
    const value = items.length ? `${num(sum("done"))} / ${num(sum("total"))}` : "Unavailable";
    if (key !== "content") return value;
    const excluded = available.length - items.length;
    return `${value} (${items.length}/${mods.length} current ports; ${excluded} label/historical rows excluded)`;
  };
  const done = mods.filter((m) => m.state === "done").length;
  $("readings").innerHTML = [
    ["Ports marked done", `${done} / ${mods.length}`],
    ["Current catalog / recipe matches", total("content")],
    ["Mechanics checked", total("mechanics")],
    ["Bot + client scenarios", `${num(t.scenarios.bot)} + ${num(t.scenarios.client)}`],
  ].map(([k, v]) => `<div><dt>${k}</dt><dd>${v}</dd></div>`).join("");
  const basisName = (c) => ({
    "registry-catalog": "registry IDs", "recipe-files": "recipe IDs",
    "language-label-estimate": "label estimate", "historical-label-estimate": "historical label estimate",
    "historical-registry-catalog": "historical registry IDs", "historical-recipe-files": "historical recipe IDs",
    "unavailable": "unavailable",
  })[c?.content_basis] ?? "legacy estimate";
  const basisNote = (c) => {
    if (c?.content_basis === "unavailable") return `<p class="note">Content unavailable: ${esc(c.content_reason ?? "no matching cached release")}. No absence or completion is inferred.</p>`;
    if (!c || c.total == null) return "";
    const exact = c.content_basis === "registry-catalog";
    const recipes = c.content_basis === "recipe-files";
    const historicalExact = c.content_basis === "historical-registry-catalog";
    const historicalRecipes = c.content_basis === "historical-recipe-files";
    const explanation = exact ? "Release-pinned registry catalog matched against native source names, not live native registration."
      : recipes ? "Recipe-file IDs matched against the port's recipe files."
      : historicalExact ? "Historical registry-catalog count without a matching current catalog receipt; not current registration."
      : historicalRecipes ? "Historical recipe-file count; not current coverage."
      : "Language labels and resource metadata are an estimate, not a complete registry inventory; unmatched labels may be aliases or nonregistered text.";
    return `<p class="note">Content basis: ${esc(basisName(c))}. ${explanation}${c.registry_catalog_available
      ? " A release catalog is available for the next authorized private measurement; this historical count has not been refreshed." : ""}</p>`;
  };
  const meter = (c, basis = "") => c?.total
    ? `<span class="bar-value"><strong>${pctText(pctOf(c))}</strong> ${num(c.done)} / ${num(c.total)}${basis ? ` <small>${esc(basis)}</small>` : ""}</span>
       <span class="meter"><i style="width:${pctOf(c) * 100}%"></i></span>`
    : c?.content_basis === "unavailable" ? "Unavailable" : "Not measured";
  const detail = (m, q) => {
    const c = m.c;
    const groups = Object.entries(c?.kinds ?? {});
    const missing = groups.map(([kind]) => [kind, (c.missing ?? []).filter((x) => x[0] === kind)
      .map((x) => x[1]).sort((a, b) => Number(b.toLowerCase().includes(q)) - Number(a.toLowerCase().includes(q)))])
      .filter(([, names]) => names.length);
    const source = c?.private
      ? `<p class="note">Private code. Measured ${esc(day(c.measured))} from <code>${esc(c.branch)}</code> at <code>${esc(c.commit)}</code>.</p>`
      : !c?.slug && c && !c.content_basis ? '<p class="note">Not on Modrinth, so its content is not counted.</p>' : "";
    const links = [
      m.issue && `<a href="${repo}/issues/${m.issue}">Issue #${m.issue}</a>`,
      c?.slug && `<a href="https://modrinth.com/mod/${esc(c.slug)}">Release${c.version ? ` ${esc(c.version)}` : ""}</a>`,
      c?.crate && !c.private && `<a href="${repo}/tree/main/mods/${esc(c.crate)}">mods/${esc(c.crate)}</a>`,
      `<a href="${repo}/pulls?q=${encodeURIComponent(`is:pr ${m.name}`)}">Pull requests</a>`,
    ].filter(Boolean).join("");
    const chips = (names) => names.map((name) => `<code>${esc(name)}</code>`).join(" ");
    return `<div class="detail">
      <p>${esc(m.owner)} · ${c ? `${num(c.scenarios.bot)} bot and ${num(c.scenarios.client)} client scenarios` : "No scenario data"}
      · ${num(m.open)} open PRs · ${num(m.week)} merged in 7 days</p>
      ${basisNote(c)}
      ${groups.length ? `<dl class="kinds">${groups.map(([kind, [d, n]]) => `<div><dt>${KIND[kind] ?? esc(kind)}</dt><dd>${num(d)} / ${num(n)}</dd></div>`).join("")}</dl>` : ""}
      ${m.remaining ? `<h4>Backlog notes</h4><p>${md(m.remaining)}</p>` : ""}
      ${missing.map(([kind, names]) => `<h4>${["registry-catalog", "historical-registry-catalog", "recipe-files", "historical-recipe-files"].includes(c?.content_basis)
        ? "Unmatched IDs" : "Unmatched labels"} · ${(KIND[kind] ?? esc(kind)).toLowerCase()} (${num(names.length)})</h4>
          <p>${chips(names.slice(0, SHOW))}</p>
          ${names.length > SHOW ? `<details><summary>Show ${num(names.length - SHOW)} more</summary><p>${chips(names.slice(SHOW))}</p></details>` : ""}`).join("")}
      ${source}<p class="links">${links}</p>
    </div>`;
  };
  const row = (m, q) => {
    const open = q && !m.name.toLowerCase().includes(q) && !m.owner.toLowerCase().includes(q);
    return `<li><details class="mod"${open ? " open" : ""}>
      <summary>
        <strong>${esc(m.name)}${m.c?.private ? " (private)" : ""}</strong>
        <span class="state" data-state="${m.state}">${STATE[m.state]}</span>
        <span class="content"><span class="col-name">Content </span>${meter(m.c, basisName(m.c))}</span>
        <span class="mechanics"><span class="col-name">Mechanics </span>${meter(m.c?.mechanics)}</span>
      </summary>
      ${open ? detail(m, q) : ""}
    </details></li>`;
  };
  const sorters = {
    left: (a, b) => b.left - a.left || (a.f ?? 1) - (b.f ?? 1),
    pct: (a, b) => (a.f ?? 2) - (b.f ?? 2) || b.left - a.left,
    mechanics: (a, b) => (pctOf(a.c?.mechanics) ?? 2) - (pctOf(b.c?.mechanics) ?? 2),
    name: (a, b) => a.name.localeCompare(b.name),
  };
  const limit = 8;
  const render = (all = false) => {
    const q = $("port-search").value.trim().toLowerCase();
    const filter = $("port-filter").value;
    const compare = sorters[$("port-sort").value];
    const matches = mods.filter((m) => (filter === "all" || m.state === filter) && m.haystack.includes(q))
      .sort((a, b) => compare(a, b) || sorters.name(a, b));
    const shown = all || q ? matches : matches.slice(0, limit);
    $("results").textContent = matches.length ? `Showing ${shown.length} of ${matches.length} matching ports` : "No matching ports.";
    $("show-ports").hidden = shown.length === matches.length;
    $("show-ports").textContent = `Show all ${matches.length} matching ports`;
    $("ports").innerHTML = shown.map((m) => row(m, q)).join("");
    $("ports").querySelectorAll(".mod").forEach((el, i) => {
      if (!el.open) el.addEventListener("toggle", () => el.insertAdjacentHTML("beforeend", detail(shown[i], q)), { once: true });
    });
  };
  for (const id of ["port-filter", "port-sort", "port-search"]) $(id).oninput = () => render();
  $("show-ports").onclick = () => {
    render(true);
    $("ports").children[limit]?.querySelector("summary").focus();
  };
  $("reset").onclick = () => {
    $("port-search").value = "";
    $("port-filter").value = "all";
    $("port-sort").value = "left";
    render();
    $("port-search").focus();
  };
  render();

  // Now
  const activityLimit = 10;
  const list = (el, items, render) => {
    if (el.id !== "doing" && t.openPrs == null && !items.length) {
      el.innerHTML = '<li>GitHub data unavailable.</li>';
      return;
    }
    const shown = items.slice(0, activityLimit);
    el.innerHTML = shown.map(render).join("") || '<li class="empty">Nothing right now.</li>';
    if (items.length > activityLimit) {
      const btn = document.createElement("button");
      btn.className = "more";
      btn.type = "button";
      btn.textContent = `Show all ${items.length}`;
      btn.onclick = () => {
        el.innerHTML = items.map(render).join("");
        btn.remove();
      };
      el.after(btn);
    }
  };
  const doing = [
    ...mods.filter((p) => p.state === "doing").map((p) => ({ name: p.name, who: p.who ?? p.owner, issue: p.issue })),
    ...areaRows.filter((r) => r.state === "doing").map((r) => ({ name: `${r.id} ${r.name}`, who: r.who, issue: r.issue })),
  ];
  $("doing-count").textContent = doing.length;
  list($("doing"), doing, (d) => `<li><span class="title">${esc(d.name)}</span><span class="meta">${issue(d.issue)}</span>${d.who ? `<span class="sub">${esc(d.who)}</span>` : ""}</li>`);

  $("prs-count").textContent = num(t.openPrs);
  list($("prs"), [...data.openPrs].sort((a, b) => Date.parse(b.updated) - Date.parse(a.updated)), (p) =>
    `<li><span class="num">#${p.number}</span><span class="title"><a href="${repo}/pull/${p.number}">${esc(p.title)}</a></span><span class="meta">${p.draft ? '<span class="tag">draft</span> ' : ""}${ago(p.updated)}</span><span class="sub">${esc(p.author)}</span></li>`);
  $("area-count").textContent = `${t.areas.done} done · ${t.areas.doing} in progress · ${t.areas.todo} not started`;
  $("areas").innerHTML = data.areas.map((a) => `
    <details><summary>${esc(a.title)} (${a.rows.filter((r) => r.state === "done").length}/${a.rows.length} done)</summary>
      <ul class="rows">${a.rows.map((r) => `<li>
        <strong>${esc(r.id)} ${esc(r.name)}</strong><span class="state" data-state="${r.state}">${STATE[r.state]}</span>
        <span class="sub">${md(r.remaining)} ${issue(r.issue)}</span></li>`).join("")}</ul>
    </details>`).join("");

  const days = data.activity;
  const measured = days.filter((d) => d.commits != null);
  const sum = measured.reduce((n, d) => n + d.commits, 0);
  const max = Math.max(1, ...measured.map((d) => d.commits));
  $("chart").innerHTML = measured.length ? `
    <figcaption>${num(sum)} commits to main across ${measured.length} reported days · ${num(t.merged30)} PRs merged in 30 days</figcaption>
    <div class="plot" aria-hidden="true">${days.map((d) => `<i title="${day(d.day)} · ${num(d.commits)}" style="height:${100 * (d.commits ?? 0) / max}%"></i>`).join("")}</div>
    <div class="results">${day(days[0].day)} <span>${day(days.at(-1).day)}</span></div>
    <details><summary>Daily commit counts</summary><ul class="daily">${days.map((d) => `<li>${day(d.day)} · ${num(d.commits)}</li>`).join("")}</ul></details>`
    : `<a href="${repo}/commits/main/">View commit history on GitHub</a>`;
  list($("merged"), data.merged, (p) => `<li><span class="num">#${p.number}</span><span class="title"><a href="${repo}/pull/${p.number}">${esc(p.title)}</a></span><span class="meta">${ago(p.merged)}</span><span class="sub">${esc(p.author)}</span></li>`);
  list($("closed"), data.closedIssues, (i) => `<li><span class="num">#${i.number}</span><span class="title"><a href="${repo}/issues/${i.number}">${esc(i.title)}</a></span><span class="meta">${ago(i.closed)}</span></li>`);
})();
