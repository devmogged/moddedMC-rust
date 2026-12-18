// Independent contributor telemetry computed directly from Git history.
const SVG_NS = "http://www.w3.org/2000/svg";
const PALETTE = [
  "#77e3cb",
  "#c0b5f2",
  "#ffb168",
  "#7ec8ff",
  "#ff8598",
  "#ffe084",
  "#96f2a2",
  "#f4a6ff",
];
const AREA_LABELS = {
  mods: "Mods (mods/)",
  core: "Core (host, api, engine, packer)",
  client: "Client & companion",
  tooling: "Tooling, scripts & CI",
  tests: "Tests & packs",
  docs: "Documentation",
  site: "Website (site/)",
  other: "Root & config",
};
const LANG_LABELS = {
  rs: "Rust (.rs / .rs.in)",
  py: "Python (.py)",
  data: "Data & config (JSON / TOML / YAML)",
  java: "Java (.java)",
  md: "Markdown (.md)",
  web: "Web (JS / HTML / CSS / SVG)",
  shell: "Shell & PowerShell",
  other: "Other & binary",
};
const SIZE_LABELS = [
  "XS (0 to 10 lines)",
  "S (11 to 100 lines)",
  "M (101 to 500 lines)",
  "L (501 to 2,000 lines)",
  "XL (2,000+ lines)",
];
const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const $ = (id) => document.getElementById(id);
const fmt = (n) => Math.round(n).toLocaleString("en-US");
const fmtDec = (n, d = 1) => Number(n).toLocaleString("en-US", { maximumFractionDigits: d, minimumFractionDigits: d });
const signed = (n) => (n > 0 ? "+" : n < 0 ? "−" : "") + fmt(Math.abs(n));
const pct = (part, total) => (total > 0 ? ((100 * part) / total).toFixed(1) + "%" : "0.0%");

function compact(n) {
  const abs = Math.abs(n);
  const sign = n < 0 ? "−" : "";
  if (abs >= 1e6) return sign + (abs / 1e6).toFixed(abs >= 1e7 ? 1 : 2).replace(/\.?0+$/, "") + "M";
  if (abs >= 1e3) return sign + (abs / 1e3).toFixed(abs >= 1e5 ? 0 : 1).replace(/\.0$/, "") + "k";
  return sign + String(Math.round(abs));
}

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, val] of Object.entries(props)) {
    if (val === undefined || val === null || val === false) continue;
    if (key === "class") node.className = val;
    else if (key === "text") node.textContent = val;
    else if (key === "style" && typeof val === "object") Object.assign(node.style, val);
    else if (key === "dataset" && typeof val === "object") Object.assign(node.dataset, val);
    else if (key.startsWith("on") && typeof val === "function") node.addEventListener(key.slice(2), val);
    else node.setAttribute(key, String(val));
  }
  for (const child of children) {
    if (child !== undefined && child !== null && child !== false) node.append(child);
  }
  return node;
}

function svgEl(tag, attrs = {}, ...children) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [key, val] of Object.entries(attrs)) {
    if (val !== undefined && val !== null) node.setAttribute(key, String(val));
  }
  for (const child of children) {
    if (child) node.append(child);
  }
  return node;
}

function parseDay(iso) {
  return new Date(iso + "T00:00:00Z");
}

function formatDay(date) {
  return date.toISOString().slice(0, 10);
}

function addDays(iso, delta) {
  const d = parseDay(iso);
  d.setUTCDate(d.getUTCDate() + delta);
  return formatDay(d);
}

function diffDays(fromIso, toIso) {
  const diff = Math.round((parseDay(toIso) - parseDay(fromIso)) / 86400000);
  return Math.max(1, diff + 1);
}

function isoWeekday(iso) {
  // Monday = 0 ... Sunday = 6
  return (parseDay(iso).getUTCDay() + 6) % 7;
}

function mondayOf(iso) {
  return addDays(iso, -isoWeekday(iso));
}

function enumerateDays(fromIso, toIso) {
  const days = [];
  const total = Math.min(diffDays(fromIso, toIso), 4000);
  for (let i = 0; i < total; i++) days.push(addDays(fromIso, i));
  return days;
}

function shortDate(iso) {
  const d = parseDay(iso);
  return MONTHS[d.getUTCMonth()] + " " + d.getUTCDate();
}

function longestStreak(sortedDays) {
  let best = 0;
  let run = 0;
  let prev = null;
  for (const day of sortedDays) {
    if (prev !== null && addDays(prev, 1) === day) run += 1;
    else run = 1;
    if (run > best) best = run;
    prev = day;
  }
  return best;
}

function csvCell(value) {
  const text = String(value);
  const safe = /^[\s]*[=+@-]/.test(text) ? "'" + text : text;
  return '"' + safe.replace(/"/g, '""') + '"';
}

function downloadCsv(rows, fromIso, toIso) {
  const header = [
    "Contributor",
    "Commits",
    "Non-merge commits",
    "Merge commits",
    "Additions",
    "Deletions",
    "Net lines",
    "Files changed",
    "Active days",
    "Commits per active day",
    "Avg lines per non-merge commit",
    "Longest streak (days)",
    "Commit share (%)",
  ].join(",");
  const totalCommits = rows.reduce((s, r) => s + r.commits, 0);
  const lines = [
    header,
    ...rows.map((r) => [
      csvCell(r.author),
      r.commits,
      r.non_merge_commits,
      r.merges,
      r.additions,
      r.deletions,
      r.net,
      r.files,
      r.active_days,
      r.commits_per_day.toFixed(2),
      Math.round(r.avg_commit),
      r.streak,
      totalCommits > 0 ? ((100 * r.commits) / totalCommits).toFixed(2) : "0.00",
    ].join(",")),
  ];
  const blob = new Blob([lines.join("\r\n")], { type: "text/csv;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const link = el("a", {
    href: url,
    download: `moddedMC-rust-contributors-${fromIso}-to-${toIso}.csv`,
  });
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function buildAuthorColors(data) {
  const ranked = data.authors
    .map((a) => ({
      author: a.author,
      commits: a.days.reduce((s, d) => s + (d.commits || 0), 0),
    }))
    .sort((a, b) => b.commits - a.commits || a.author.localeCompare(b.author));
  const map = new Map();
  ranked.forEach((item, idx) => map.set(item.author, PALETTE[idx % PALETTE.length]));
  return map;
}

function getRepoBounds(data) {
  let first = data.first_day || null;
  let last = data.last_day || null;
  if (!first || !last) {
    for (const a of data.authors) {
      for (const d of a.days) {
        if (!first || d.day < first) first = d.day;
        if (!last || d.day > last) last = d.day;
      }
    }
  }
  const fallback = formatDay(new Date(data.generated || Date.now()));
  return { first: first || fallback, last: last || fallback };
}

function aggregateRange(data, fromIso, toIso, selectedAuthor) {
  const authorSummaries = [];
  const allDaysMap = new Map();
  const weekdays = Array.from({ length: 7 }, () => ({ commits: 0, lines: 0 }));
  const hours = Array(24).fill(0);
  const sizes = [0, 0, 0, 0, 0];
  const areas = new Map();
  const langs = new Map();
  const mods = new Map();

  let grandCommits = 0;
  let grandAdditions = 0;

  for (const rawAuthor of data.authors) {
    const filteredDays = rawAuthor.days.filter((d) => d.day >= fromIso && d.day <= toIso);
    let commits = 0;
    let nonMerge = 0;
    let additions = 0;
    let deletions = 0;
    let files = 0;
    let maxCommit = 0;
    let peakDay = null;
    let peakDayCommits = 0;
    const authorAreas = new Map();
    const authorDayMap = new Map();

    for (const d of filteredDays) {
      const c = d.commits || 0;
      const nm = d.non_merge_commits || 0;
      const a = d.additions || 0;
      const del = d.deletions || 0;
      const f = d.files || 0;
      commits += c;
      nonMerge += nm;
      additions += a;
      deletions += del;
      files += f;
      if ((d.max_commit || 0) > maxCommit) maxCommit = d.max_commit || 0;
      if (c > peakDayCommits) {
        peakDayCommits = c;
        peakDay = d.day;
      }
      authorDayMap.set(d.day, { commits: c, additions: a, deletions: del, files: f });
      if (d.areas) {
        for (const [k, v] of Object.entries(d.areas)) {
          const prev = authorAreas.get(k) || [0, 0, 0];
          prev[0] += v[0];
          prev[1] += v[1];
          prev[2] += v[2];
          authorAreas.set(k, prev);
        }
      }
    }

    if (commits === 0) continue;
    grandCommits += commits;
    grandAdditions += additions;
    const activeDays = filteredDays.length;
    const sortedDayKeys = filteredDays.map((d) => d.day).sort();
    const merges = commits - nonMerge;
    const net = additions - deletions;

    authorSummaries.push({
      author: rawAuthor.author,
      days: filteredDays,
      dayMap: authorDayMap,
      commits,
      non_merge_commits: nonMerge,
      merges,
      additions,
      deletions,
      net,
      files,
      max_commit: maxCommit,
      active_days: activeDays,
      commits_per_day: activeDays > 0 ? commits / activeDays : 0,
      avg_commit: nonMerge > 0 ? (additions + deletions) / nonMerge : 0,
      streak: longestStreak(sortedDayKeys),
      peak_day: peakDay,
      peak_day_commits: peakDayCommits,
      areas: authorAreas,
    });

    if (selectedAuthor !== "all" && rawAuthor.author !== selectedAuthor) continue;

    for (const d of filteredDays) {
      const c = d.commits || 0;
      const nm = d.non_merge_commits || 0;
      const a = d.additions || 0;
      const del = d.deletions || 0;
      const f = d.files || 0;
      const agg = allDaysMap.get(d.day) || {
        day: d.day,
        commits: 0,
        non_merge_commits: 0,
        additions: 0,
        deletions: 0,
        files: 0,
        byAuthor: new Map(),
      };
      agg.commits += c;
      agg.non_merge_commits += nm;
      agg.additions += a;
      agg.deletions += del;
      agg.files += f;
      agg.byAuthor.set(rawAuthor.author, { commits: c, additions: a, deletions: del, files: f });
      allDaysMap.set(d.day, agg);

      const wd = isoWeekday(d.day);
      weekdays[wd].commits += c;
      weekdays[wd].lines += a + del;

      if (d.hours) {
        for (const [hKey, hCount] of Object.entries(d.hours)) {
          const idx = Number(hKey);
          if (idx >= 0 && idx < 24) hours[idx] += hCount;
        }
      }
      if (Array.isArray(d.sizes)) {
        for (let i = 0; i < 5; i++) sizes[i] += d.sizes[i] || 0;
      }
      const mergeTriplet = (target, src) => {
        if (!src) return;
        for (const [k, v] of Object.entries(src)) {
          const prev = target.get(k) || [0, 0, 0];
          prev[0] += v[0];
          prev[1] += v[1];
          prev[2] += v[2];
          target.set(k, prev);
        }
      };
      mergeTriplet(areas, d.areas);
      mergeTriplet(langs, d.langs);
      mergeTriplet(mods, d.mods);
    }
  }

  for (const a of authorSummaries) {
    a.share = grandCommits > 0 ? (100 * a.commits) / grandCommits : 0;
    a.line_share = grandAdditions > 0 ? (100 * a.additions) / grandAdditions : 0;
  }

  const scopedAuthors = selectedAuthor === "all"
    ? authorSummaries
    : authorSummaries.filter((a) => a.author === selectedAuthor);

  const totals = scopedAuthors.reduce(
    (acc, a) => {
      acc.commits += a.commits;
      acc.non_merge_commits += a.non_merge_commits;
      acc.merges += a.merges;
      acc.additions += a.additions;
      acc.deletions += a.deletions;
      acc.files += a.files;
      if (a.max_commit > acc.max_commit) acc.max_commit = a.max_commit;
      return acc;
    },
    { commits: 0, non_merge_commits: 0, merges: 0, additions: 0, deletions: 0, files: 0, max_commit: 0 },
  );
  totals.net = totals.additions - totals.deletions;

  const activeDayKeys = [...allDaysMap.keys()].sort();
  totals.active_days = activeDayKeys.length;
  totals.calendar_days = diffDays(fromIso, toIso);
  totals.streak = longestStreak(activeDayKeys);
  totals.peak_day = null;
  totals.peak_commits = 0;
  for (const [day, d] of allDaysMap) {
    if (d.commits > totals.peak_commits) {
      totals.peak_commits = d.commits;
      totals.peak_day = day;
    }
  }

  return {
    authorSummaries,
    scopedAuthors,
    totals,
    allDaysMap,
    weekdays,
    hours,
    sizes,
    areas,
    langs,
    mods,
  };
}

function buildBuckets(fromIso, toIso, allDaysMap, gran) {
  const calendarDays = enumerateDays(fromIso, toIso);
  if (gran === "weekly") {
    const map = new Map();
    for (const day of calendarDays) {
      const wk = mondayOf(day);
      let b = map.get(wk);
      if (!b) {
        b = {
          key: wk,
          label: shortDate(wk),
          fullLabel: "Week of " + wk,
          commits: 0,
          non_merge_commits: 0,
          additions: 0,
          deletions: 0,
          files: 0,
          byAuthor: new Map(),
        };
        map.set(wk, b);
      }
      const d = allDaysMap.get(day);
      if (d) {
        b.commits += d.commits;
        b.non_merge_commits += d.non_merge_commits;
        b.additions += d.additions;
        b.deletions += d.deletions;
        b.files += d.files;
        for (const [name, av] of d.byAuthor) {
          const prev = b.byAuthor.get(name) || { commits: 0, additions: 0, deletions: 0, files: 0 };
          prev.commits += av.commits;
          prev.additions += av.additions;
          prev.deletions += av.deletions;
          prev.files += av.files;
          b.byAuthor.set(name, prev);
        }
      }
    }
    return [...map.values()].map((b) => ({ ...b, net: b.additions - b.deletions }));
  }

  let runCommits = 0;
  let runNonMerge = 0;
  let runAdds = 0;
  let runDels = 0;
  let runFiles = 0;
  return calendarDays.map((day) => {
    const d = allDaysMap.get(day);
    const commits = d ? d.commits : 0;
    const nm = d ? d.non_merge_commits : 0;
    const additions = d ? d.additions : 0;
    const deletions = d ? d.deletions : 0;
    const files = d ? d.files : 0;
    runCommits += commits;
    runNonMerge += nm;
    runAdds += additions;
    runDels += deletions;
    runFiles += files;
    if (gran === "cumulative") {
      return {
        key: day,
        label: shortDate(day),
        fullLabel: day + " (cumulative)",
        commits: runCommits,
        non_merge_commits: runNonMerge,
        additions: runAdds,
        deletions: runDels,
        net: runAdds - runDels,
        files: runFiles,
        deltaCommits: commits,
        deltaAdditions: additions,
        deltaDeletions: deletions,
        byAuthor: d ? d.byAuthor : new Map(),
      };
    }
    return {
      key: day,
      label: shortDate(day),
      fullLabel: day,
      commits,
      non_merge_commits: nm,
      additions,
      deletions,
      net: additions - deletions,
      files,
      byAuthor: d ? d.byAuthor : new Map(),
    };
  });
}

function renderKpiStrip(container, totals, compactMode) {
  container.replaceChildren();
  const churn = totals.additions + totals.deletions;
  const delRatio = totals.additions > 0 ? ((100 * totals.deletions) / totals.additions).toFixed(1) + "% of added" : "No additions";
  const avgCommitLines = totals.non_merge_commits > 0 ? fmt(churn / totals.non_merge_commits) : "0";
  const avgFiles = totals.non_merge_commits > 0 ? fmtDec(totals.files / totals.non_merge_commits, 1) : "0.0";
  const commitsPerActive = totals.active_days > 0 ? fmtDec(totals.commits / totals.active_days, 1) : "0.0";

  const cards = compactMode
    ? [
        {
          label: "Total commits",
          value: fmt(totals.commits),
          sub: `${fmt(totals.non_merge_commits)} non-merge · ${fmt(totals.merges)} merges`,
          tone: "sky",
        },
        {
          label: "Lines added",
          value: "+" + fmt(totals.additions),
          sub: `Avg ${avgCommitLines} lines / non-merge commit`,
          tone: "mint",
        },
        {
          label: "Lines deleted",
          value: "−" + fmt(totals.deletions),
          sub: `Net ${signed(totals.net)} · ${delRatio}`,
          tone: "peach",
        },
        {
          label: "Files & activity",
          value: fmt(totals.files) + " files",
          sub: `${totals.active_days}/${totals.calendar_days} active days · ${totals.streak}d streak`,
          tone: "lilac",
        },
      ]
    : [
        {
          label: "Total commits",
          value: fmt(totals.commits),
          sub: `${fmt(totals.non_merge_commits)} non-merge · ${fmt(totals.merges)} merges · ${commitsPerActive}/active day`,
          tone: "sky",
        },
        {
          label: "Lines added",
          value: "+" + fmt(totals.additions),
          sub: `Avg ${avgCommitLines} churn lines / non-merge commit`,
          tone: "mint",
        },
        {
          label: "Lines deleted",
          value: "−" + fmt(totals.deletions),
          sub: delRatio,
          tone: "peach",
        },
        {
          label: "Net line growth",
          value: signed(totals.net),
          sub: `Gross churn ${compact(churn)} lines`,
          tone: totals.net >= 0 ? "mint" : "peach",
        },
        {
          label: "Files touched",
          value: fmt(totals.files),
          sub: `Avg ${avgFiles} files / non-merge commit`,
          tone: "lilac",
        },
        {
          label: "Active days & peak",
          value: `${totals.active_days} / ${totals.calendar_days}d`,
          sub: totals.peak_day
            ? `Streak ${totals.streak}d · Peak ${totals.peak_day} (${fmt(totals.peak_commits)})`
            : "No commits in selected range",
          tone: "gold",
        },
      ];

  for (const card of cards) {
    container.append(
      el(
        "div",
        { class: "contrib-kpi", dataset: { tone: card.tone } },
        el("dt", { text: card.label }),
        el("dd", { text: card.value }),
        el("small", { text: card.sub }),
      ),
    );
  }
}

function renderTimeline(container, tooltip, legendEl, buckets, state, authorColors, scopedAuthors) {
  container.replaceChildren();
  legendEl.replaceChildren();
  tooltip.hidden = true;

  if (!buckets.length) {
    container.append(el("p", { class: "contrib-empty", text: "No days in the selected range." }));
    return;
  }

  const W = 980;
  const H = 310;
  const pad = { top: 20, right: 18, bottom: 34, left: 64 };
  const plotW = W - pad.left - pad.right;
  const plotH = H - pad.top - pad.bottom;
  const n = buckets.length;
  const step = plotW / Math.max(1, n);
  const barW = Math.max(2, Math.min(34, step * 0.72));
  const xCenter = (i) => pad.left + (i + 0.5) * step;

  const svg = svgEl("svg", {
    viewBox: `0 0 ${W} ${H}`,
    role: "img",
    "aria-label": `${state.gran} ${state.metric} timeline`,
  });

  const metric = state.metric;
  const gran = state.gran;
  const activeColor = state.author !== "all" ? (authorColors.get(state.author) || "#77e3cb") : "#77e3cb";

  const drawGrid = (ticks, mapY) => {
    for (const val of ticks) {
      const y = mapY(val);
      svg.append(svgEl("line", {
        x1: pad.left,
        x2: W - pad.right,
        y1: y,
        y2: y,
        class: val === 0 ? "contrib-zero-line" : "contrib-grid-line",
      }));
      const lbl = svgEl("text", {
        x: pad.left - 8,
        y: y + 4,
        "text-anchor": "end",
        class: "contrib-axis-label",
      });
      lbl.textContent = val === 0 ? "0" : compact(val);
      svg.append(lbl);
    }
  };

  if (gran === "cumulative") {
    if (metric === "lines") {
      const maxVal = Math.max(1, ...buckets.map((b) => Math.max(b.additions, b.deletions)));
      const mapY = (v) => pad.top + plotH - (v / maxVal) * plotH;
      drawGrid([0, maxVal * 0.25, maxVal * 0.5, maxVal * 0.75, maxVal], mapY);

      const makeArea = (vals, fill, stroke, opacity) => {
        const pts = vals.map((v, i) => `${xCenter(i).toFixed(1)},${mapY(v).toFixed(1)}`);
        const baseY = (pad.top + plotH).toFixed(1);
        const areaD = `M ${xCenter(0).toFixed(1)},${baseY} L ${pts.join(" L ")} L ${xCenter(n - 1).toFixed(1)},${baseY} Z`;
        svg.append(svgEl("path", { d: areaD, fill, "fill-opacity": opacity }));
        svg.append(svgEl("path", { d: "M " + pts.join(" L "), fill: "none", stroke, "stroke-width": 2.4 }));
      };
      makeArea(buckets.map((b) => b.additions), "#77e3cb", "#77e3cb", 0.2);
      makeArea(buckets.map((b) => b.deletions), "#ffb168", "#ffb168", 0.18);
      const netPts = buckets.map((b, i) => `${xCenter(i).toFixed(1)},${mapY(Math.max(0, b.net)).toFixed(1)}`);
      svg.append(svgEl("path", {
        d: "M " + netPts.join(" L "),
        fill: "none",
        stroke: "#c0b5f2",
        "stroke-width": 2,
        "stroke-dasharray": "5 3",
      }));
      legendEl.append(
        legendItem("#77e3cb", "Cumulative additions"),
        legendItem("#ffb168", "Cumulative deletions"),
        legendItem("#c0b5f2", "Cumulative net lines"),
      );
    } else {
      const vals = buckets.map((b) => (metric === "net" ? b.net : metric === "files" ? b.files : b.commits));
      const minV = Math.min(0, ...vals);
      const maxV = Math.max(1, ...vals);
      const span = Math.max(1, maxV - minV);
      const mapY = (v) => pad.top + ((maxV - v) / span) * plotH;
      const ticks = minV < 0 ? [minV, 0, maxV * 0.5, maxV] : [0, maxV * 0.25, maxV * 0.5, maxV * 0.75, maxV];
      drawGrid(ticks, mapY);

      const zeroY = mapY(0);
      const pts = vals.map((v, i) => `${xCenter(i).toFixed(1)},${mapY(v).toFixed(1)}`);
      const areaD = `M ${xCenter(0).toFixed(1)},${zeroY.toFixed(1)} L ${pts.join(" L ")} L ${xCenter(n - 1).toFixed(1)},${zeroY.toFixed(1)} Z`;
      const stroke = metric === "files" ? "#c0b5f2" : activeColor;
      svg.append(svgEl("path", { d: areaD, fill: stroke, "fill-opacity": 0.22 }));
      svg.append(svgEl("path", { d: "M " + pts.join(" L "), fill: "none", stroke, "stroke-width": 2.5 }));
      const labelMap = { net: "Cumulative net lines", commits: "Cumulative commits", files: "Cumulative files touched" };
      legendEl.append(legendItem(stroke, labelMap[metric]));
    }
  } else if (metric === "lines") {
    const maxAdd = Math.max(1, ...buckets.map((b) => b.additions));
    const maxDel = Math.max(1, ...buckets.map((b) => b.deletions));
    // Allocate vertical space proportionally while keeping deletions clearly legible.
    const totalRange = maxAdd + maxDel;
    const addShare = Math.min(0.78, Math.max(0.55, maxAdd / Math.max(1, totalRange)));
    const zeroY = pad.top + plotH * addShare;
    const upH = zeroY - pad.top;
    const downH = pad.top + plotH - zeroY;
    const mapUp = (v) => zeroY - (v / maxAdd) * upH;
    const mapDown = (v) => zeroY + (v / maxDel) * downH;

    // Gridlines above and below zero
    for (const frac of [1, 0.5]) {
      const y = mapUp(maxAdd * frac);
      svg.append(svgEl("line", { x1: pad.left, x2: W - pad.right, y1: y, y2: y, class: "contrib-grid-line" }));
      const lbl = svgEl("text", { x: pad.left - 8, y: y + 4, "text-anchor": "end", class: "contrib-axis-label" });
      lbl.textContent = "+" + compact(maxAdd * frac);
      svg.append(lbl);
    }
    svg.append(svgEl("line", { x1: pad.left, x2: W - pad.right, y1: zeroY, y2: zeroY, class: "contrib-zero-line" }));
    const zeroLbl = svgEl("text", { x: pad.left - 8, y: zeroY + 4, "text-anchor": "end", class: "contrib-axis-label" });
    zeroLbl.textContent = "0";
    svg.append(zeroLbl);
    const yDel = mapDown(maxDel);
    svg.append(svgEl("line", { x1: pad.left, x2: W - pad.right, y1: yDel, y2: yDel, class: "contrib-grid-line" }));
    const delLbl = svgEl("text", { x: pad.left - 8, y: yDel + 4, "text-anchor": "end", class: "contrib-axis-label" });
    delLbl.textContent = "−" + compact(maxDel);
    svg.append(delLbl);

    const netPts = [];
    for (let i = 0; i < n; i++) {
      const b = buckets[i];
      const x = xCenter(i) - barW / 2;
      if (b.additions > 0) {
        const h = Math.max(1.5, (b.additions / maxAdd) * upH);
        svg.append(svgEl("rect", { x, y: zeroY - h, width: barW, height: h, rx: 1.5, fill: "#77e3cb" }));
      }
      if (b.deletions > 0) {
        const h = Math.max(1.5, (b.deletions / maxDel) * downH);
        svg.append(svgEl("rect", { x, y: zeroY, width: barW, height: h, rx: 1.5, fill: "#ffb168" }));
      }
      const ny = b.net >= 0 ? mapUp(Math.min(maxAdd, b.net)) : mapDown(Math.min(maxDel, -b.net));
      netPts.push(`${xCenter(i).toFixed(1)},${ny.toFixed(1)}`);
    }
    if (n > 1) {
      svg.append(svgEl("path", {
        d: "M " + netPts.join(" L "),
        fill: "none",
        stroke: "#c0b5f2",
        "stroke-width": 1.6,
        "stroke-opacity": 0.9,
      }));
    }
    legendEl.append(
      legendItem("#77e3cb", "Lines added (+)"),
      legendItem("#ffb168", "Lines deleted (−)"),
      legendItem("#c0b5f2", "Net lines"),
    );
  } else if (metric === "net") {
    const vals = buckets.map((b) => b.net);
    const maxAbs = Math.max(1, ...vals.map((v) => Math.abs(v)));
    const hasNeg = vals.some((v) => v < 0);
    const minV = hasNeg ? -maxAbs : 0;
    const maxV = maxAbs;
    const span = maxV - minV;
    const mapY = (v) => pad.top + ((maxV - v) / span) * plotH;
    const ticks = hasNeg ? [-maxAbs, 0, maxAbs * 0.5, maxAbs] : [0, maxAbs * 0.5, maxAbs];
    drawGrid(ticks, mapY);
    const zeroY = mapY(0);

    for (let i = 0; i < n; i++) {
      const v = vals[i];
      if (v === 0) continue;
      const yVal = mapY(v);
      const y = Math.min(zeroY, yVal);
      const h = Math.max(1.5, Math.abs(yVal - zeroY));
      svg.append(svgEl("rect", {
        x: xCenter(i) - barW / 2,
        y,
        width: barW,
        height: h,
        rx: 1.5,
        fill: v >= 0 ? "#77e3cb" : "#ffb168",
      }));
    }
    legendEl.append(legendItem("#77e3cb", "Net positive"), legendItem("#ffb168", "Net negative"));
  } else {
    // commits or files: stacked by contributor when viewing All contributors
    const field = metric === "files" ? "files" : "commits";
    const maxVal = Math.max(1, ...buckets.map((b) => b[field]));
    const mapY = (v) => pad.top + plotH - (v / maxVal) * plotH;
    drawGrid([0, maxVal * 0.25, maxVal * 0.5, maxVal * 0.75, maxVal], mapY);

    const stackOrder = [...scopedAuthors]
      .sort((a, b) => b[field] - a[field])
      .map((a) => a.author);

    for (let i = 0; i < n; i++) {
      const b = buckets[i];
      const x = xCenter(i) - barW / 2;
      if (state.author === "all" && stackOrder.length > 1) {
        let cursor = pad.top + plotH;
        for (const name of stackOrder) {
          const av = b.byAuthor.get(name);
          const val = av ? av[field] : 0;
          if (!val) continue;
          const h = (val / maxVal) * plotH;
          cursor -= h;
          svg.append(svgEl("rect", {
            x,
            y: cursor,
            width: barW,
            height: Math.max(1, h),
            fill: authorColors.get(name) || "#77e3cb",
          }));
        }
      } else {
        const val = b[field];
        if (val > 0) {
          const h = Math.max(1.5, (val / maxVal) * plotH);
          svg.append(svgEl("rect", {
            x,
            y: pad.top + plotH - h,
            width: barW,
            height: h,
            rx: 1.5,
            fill: state.author === "all" ? "#77e3cb" : activeColor,
          }));
        }
      }
    }
    if (state.author === "all" && stackOrder.length > 1) {
      for (const name of stackOrder) legendEl.append(legendItem(authorColors.get(name), name));
    } else {
      legendEl.append(legendItem(activeColor, metric === "files" ? "Files touched" : "Commits"));
    }
  }

  // X-axis tick labels (max ~10 evenly spaced)
  const maxLabels = Math.min(n, 10);
  const labelStride = Math.max(1, Math.ceil(n / maxLabels));
  for (let i = 0; i < n; i += labelStride) {
    const lbl = svgEl("text", {
      x: xCenter(i),
      y: H - 10,
      "text-anchor": i === 0 ? "start" : i >= n - labelStride ? "end" : "middle",
      class: "contrib-axis-label",
    });
    lbl.textContent = buckets[i].label;
    svg.append(lbl);
  }
  if (n > 1 && (n - 1) % labelStride !== 0) {
    const lastLbl = svgEl("text", {
      x: xCenter(n - 1),
      y: H - 10,
      "text-anchor": "end",
      class: "contrib-axis-label",
    });
    lastLbl.textContent = buckets[n - 1].label;
    svg.append(lastLbl);
  }

  // Interactive hover/focus columns
  const showTip = (bucket, idx) => {
    tooltip.replaceChildren();
    tooltip.append(el("strong", { text: bucket.fullLabel }));
    const addRow = (k, v, cls) =>
      tooltip.append(el("div", { class: "contrib-tt-row" }, el("span", { text: k }), el("b", { class: cls || "", text: v })));
    addRow("Commits", `${fmt(bucket.commits)} (${fmt(bucket.non_merge_commits)} non-merge)`);
    addRow("Added", "+" + fmt(bucket.additions), "add");
    addRow("Deleted", "−" + fmt(bucket.deletions), "del");
    addRow("Net", signed(bucket.net), bucket.net >= 0 ? "add" : "del");
    addRow("Files", fmt(bucket.files));
    if (gran === "cumulative" && bucket.deltaCommits !== undefined) {
      addRow("Day delta", `${fmt(bucket.deltaCommits)} commits · +${compact(bucket.deltaAdditions)}/−${compact(bucket.deltaDeletions)}`);
    } else if (bucket.byAuthor && bucket.byAuthor.size > 1) {
      const top = [...bucket.byAuthor.entries()].sort((a, b) => b[1].commits - a[1].commits)[0];
      if (top) addRow("Top author", `${top[0]} (${fmt(top[1].commits)})`);
    }
    tooltip.hidden = false;

    const shellW = container.clientWidth || W;
    const relX = (xCenter(idx) / W) * shellW;
    const tipW = tooltip.offsetWidth || 230;
    const left = Math.max(8, Math.min(shellW - tipW - 8, relX > shellW * 0.62 ? relX - tipW - 14 : relX + 14));
    tooltip.style.left = left + "px";
    tooltip.style.top = "12px";
  };

  for (let i = 0; i < n; i++) {
    const b = buckets[i];
    const hit = svgEl("rect", {
      x: pad.left + i * step,
      y: pad.top,
      width: Math.max(4, step),
      height: plotH,
      class: "contrib-hit",
      tabindex: "0",
      "aria-label": `${b.fullLabel}: ${b.commits} commits, +${b.additions} / -${b.deletions} lines`,
    });
    hit.addEventListener("mouseenter", () => showTip(b, i));
    hit.addEventListener("focus", () => showTip(b, i));
    svg.append(hit);
  }
  svg.addEventListener("mouseleave", () => {
    tooltip.hidden = true;
  });

  container.append(svg);
}

function legendItem(color, text) {
  return el(
    "span",
    { class: "contrib-legend-item" },
    el("span", { class: "contrib-legend-swatch", style: { background: color } }),
    el("span", { text }),
  );
}

function buildSparkline(author, fromIso, toIso, color) {
  const days = enumerateDays(fromIso, toIso);
  const W = 240;
  const H = 40;
  const svg = svgEl("svg", { viewBox: `0 0 ${W} ${H}`, class: "contrib-spark", "aria-hidden": "true" });
  const vals = days.map((d) => {
    const entry = author.dayMap.get(d);
    return entry ? entry.commits : 0;
  });
  const max = Math.max(1, ...vals);
  const step = W / Math.max(1, vals.length);
  if (vals.length <= 45) {
    const bw = Math.max(2, step * 0.72);
    vals.forEach((v, i) => {
      if (!v) return;
      const h = Math.max(2, (v / max) * (H - 4));
      svg.append(svgEl("rect", {
        x: i * step + (step - bw) / 2,
        y: H - h,
        width: bw,
        height: h,
        rx: 1,
        fill: color,
      }));
    });
  } else {
    const pts = vals.map((v, i) => `${(i * step + step / 2).toFixed(1)},${(H - 2 - (v / max) * (H - 6)).toFixed(1)}`);
    svg.append(svgEl("path", {
      d: `M 0,${H} L ${pts.join(" L ")} L ${W},${H} Z`,
      fill: color,
      "fill-opacity": 0.2,
    }));
    svg.append(svgEl("path", { d: "M " + pts.join(" L "), fill: "none", stroke: color, "stroke-width": 1.8 }));
  }
  return svg;
}

function renderSpotlightCards(container, authors, state, authorColors, onSelect) {
  container.replaceChildren();
  if (!authors.length) {
    container.append(el("p", { class: "contrib-empty", text: "No contributor activity in this date range." }));
    return;
  }
  const ranked = [...authors].sort((a, b) => b.commits - a.commits || a.author.localeCompare(b.author));
  ranked.forEach((a, idx) => {
    const color = authorColors.get(a.author) || "#77e3cb";
    const selected = state.author === a.author;
    const topAreas = [...a.areas.entries()]
      .map(([k, v]) => [k, v[0] + v[1]])
      .sort((x, y) => y[1] - x[1])
      .slice(0, 3);
    const totalAreaLines = [...a.areas.values()].reduce((s, v) => s + v[0] + v[1], 0);

    const card = el(
      "button",
      {
        type: "button",
        class: "contrib-card" + (selected ? " is-selected" : ""),
        "aria-pressed": selected ? "true" : "false",
        onclick: () => onSelect(selected ? "all" : a.author),
      },
      el(
        "div",
        { class: "contrib-card-top" },
        el("span", { class: "contrib-card-name" }, el("span", { class: "contrib-dot", style: { background: color } }), a.author),
        el("span", { class: "contrib-card-rank", text: `#${idx + 1} · ${a.share.toFixed(1)}% commits` }),
      ),
      el(
        "div",
        { class: "contrib-card-shares" },
        el(
          "div",
          {},
          `Commits ${a.share.toFixed(1)}%`,
          el("div", { class: "contrib-mini-bar" }, el("i", { style: { width: Math.min(100, a.share) + "%", background: color } })),
        ),
        el(
          "div",
          {},
          `Lines added ${a.line_share.toFixed(1)}%`,
          el("div", { class: "contrib-mini-bar" }, el("i", { style: { width: Math.min(100, a.line_share) + "%", background: "#77e3cb" } })),
        ),
      ),
      buildSparkline(a, state.from, state.to, color),
      el(
        "div",
        { class: "contrib-card-stats" },
        statCell("Commits", fmt(a.commits)),
        statCell("Added", "+" + compact(a.additions), "add"),
        statCell("Deleted", "−" + compact(a.deletions), "del"),
        statCell("Files", compact(a.files)),
        statCell("Active / streak", `${a.active_days}d · ${a.streak}d`),
        statCell("Avg / commit", compact(a.avg_commit) + " ln"),
      ),
    );
    if (topAreas.length) {
      card.append(
        el(
          "div",
          { class: "contrib-card-tags" },
          ...topAreas.map(([areaKey, lines]) =>
            el("span", { class: "contrib-tag", text: `${areaKey} ${pct(lines, totalAreaLines)}` }),
          ),
        ),
      );
    }
    container.append(card);
  });
}

function statCell(label, value, cls) {
  return el("div", {}, el("span", { text: label }), el("strong", { class: cls || "", text: value }));
}

function renderTripletBars(container, map, labels, mode, limit) {
  container.replaceChildren();
  const entries = [...map.entries()].map(([key, [adds, dels, files]]) => ({
    key,
    label: labels ? (labels[key] || key) : key,
    adds,
    dels,
    files,
    churn: adds + dels,
  }));
  const score = (e) => (mode === "files" ? e.files : e.churn);
  entries.sort((a, b) => score(b) - score(a) || a.key.localeCompare(b.key));
  const total = entries.reduce((s, e) => s + score(e), 0);
  const shown = limit ? entries.slice(0, limit) : entries;

  if (!shown.length || total === 0) {
    container.append(el("p", { class: "contrib-empty", text: "No file breakdown data in this range." }));
    return entries.length;
  }
  const maxVal = Math.max(1, score(shown[0]));

  for (const item of shown) {
    const val = score(item);
    const barPct = (100 * val) / maxVal;
    const track = el("div", { class: "contrib-bar-track" });
    if (mode === "files") {
      track.append(el("div", { class: "contrib-bar-seg neutral", style: { width: barPct + "%" } }));
    } else {
      const addW = item.churn > 0 ? (barPct * item.adds) / item.churn : 0;
      const delW = Math.max(0, barPct - addW);
      if (addW > 0) track.append(el("div", { class: "contrib-bar-seg add", style: { width: addW + "%" } }));
      if (delW > 0) track.append(el("div", { class: "contrib-bar-seg del", style: { width: delW + "%" } }));
    }

    const labelNode = el("span", { class: "contrib-bar-label" });
    if (labels) labelNode.textContent = item.label;
    else labelNode.append(el("code", { text: item.key }));

    const valNode = el("span", { class: "contrib-bar-val" });
    if (mode === "files") {
      valNode.textContent = `${fmt(item.files)} files (${pct(item.files, total)})`;
    } else {
      valNode.append(
        el("span", { class: "add", text: "+" + compact(item.adds) }),
        " / ",
        el("span", { class: "del", text: "−" + compact(item.dels) }),
        ` · ${pct(item.churn, total)}`,
      );
    }

    container.append(el("div", { class: "contrib-bar-row" }, el("div", { class: "contrib-bar-meta" }, labelNode, valNode), track));
  }
  return entries.length;
}

function renderCalendar(container, subEl, fromIso, toIso, allDaysMap, calMode) {
  container.replaceChildren();
  const startGrid = mondayOf(fromIso);
  const endWd = isoWeekday(toIso);
  const endGrid = addDays(toIso, 6 - endWd);
  const gridDays = enumerateDays(startGrid, endGrid);
  const weeksCount = Math.ceil(gridDays.length / 7);

  const values = [];
  for (const day of gridDays) {
    if (day < fromIso || day > toIso) continue;
    const d = allDaysMap.get(day);
    if (!d) continue;
    const v = calMode === "lines" ? d.additions + d.deletions : d.commits;
    if (v > 0) values.push(v);
  }
  const maxV = Math.max(1, ...values);
  const levelOf = (v) => {
    if (!v) return 0;
    const ratio = Math.sqrt(v / maxV);
    if (ratio >= 0.75) return 4;
    if (ratio >= 0.5) return 3;
    if (ratio >= 0.25) return 2;
    return 1;
  };

  subEl.textContent = `${values.length} active days in range · Peak daily ${calMode === "lines" ? compact(maxV) + " lines" : fmt(maxV) + " commits"}`;

  const monthsRow = el("div", {
    class: "contrib-cal-months",
    style: { gridTemplateColumns: `repeat(${weeksCount}, 16px)` },
  });
  let lastMonth = -1;
  for (let w = 0; w < weeksCount; w++) {
    const wkDay = gridDays[w * 7];
    const dtObj = parseDay(wkDay);
    const m = dtObj.getUTCMonth();
    const span = el("span");
    if (m !== lastMonth) {
      span.textContent = MONTHS[m];
      lastMonth = m;
    }
    monthsRow.append(span);
  }

  const dayLabels = el(
    "div",
    { class: "contrib-cal-days", "aria-hidden": "true" },
    el("span", { text: "Mon" }),
    el("span"),
    el("span", { text: "Wed" }),
    el("span"),
    el("span", { text: "Fri" }),
    el("span"),
    el("span", { text: "Sun" }),
  );

  const weeksGrid = el("div", { class: "contrib-cal-weeks" });
  for (const day of gridDays) {
    const out = day < fromIso || day > toIso;
    const d = out ? null : allDaysMap.get(day);
    const v = d ? (calMode === "lines" ? d.additions + d.deletions : d.commits) : 0;
    const title = out
      ? day
      : d
        ? `${day}: ${fmt(d.commits)} commits (${fmt(d.non_merge_commits)} non-merge), +${fmt(d.additions)} / −${fmt(d.deletions)} lines, ${fmt(d.files)} files`
        : `${day}: 0 commits`;
    weeksGrid.append(
      el("button", {
        type: "button",
        class: "contrib-cal-cell" + (out ? " is-out" : ""),
        dataset: { level: out ? 0 : levelOf(v) },
        title,
        "aria-label": title,
      }),
    );
  }

  container.append(
    el("div", { class: "contrib-cal-grid" }, monthsRow, el("div", { class: "contrib-cal-body" }, dayLabels, weeksGrid)),
  );
}

function renderRhythm(agg) {
  // Day of week
  const wdEl = $("contrib-weekdays");
  wdEl.replaceChildren();
  const wdMax = Math.max(1, ...agg.weekdays.map((w) => w.commits));
  let peakWd = 0;
  agg.weekdays.forEach((w, i) => {
    if (w.commits > agg.weekdays[peakWd].commits) peakWd = i;
  });
  $("contrib-weekday-sub").textContent = agg.weekdays[peakWd].commits > 0
    ? `Busiest day: ${WEEKDAYS[peakWd]} (${fmt(agg.weekdays[peakWd].commits)} commits)`
    : "No commits in selected range";
  agg.weekdays.forEach((w, i) => {
    const hPct = Math.round((100 * w.commits) / wdMax);
    wdEl.append(
      el(
        "div",
        {
          class: "contrib-vbar-col" + (w.commits > 0 && i === peakWd ? " is-peak" : ""),
          title: `${WEEKDAYS[i]}: ${fmt(w.commits)} commits · ${compact(w.lines)} lines changed`,
        },
        el("span", { class: "contrib-vbar-num", text: w.commits ? compact(w.commits) : "0" }),
        el("div", { class: "contrib-vbar-fill", style: { height: Math.max(3, hPct * 0.72) + "%" } }),
        el("span", { class: "contrib-vbar-lbl", text: WEEKDAYS[i] }),
      ),
    );
  });

  // 24h UTC histogram
  const hrEl = $("contrib-hours");
  hrEl.replaceChildren();
  const hrMax = Math.max(1, ...agg.hours);
  let peakHr = 0;
  agg.hours.forEach((c, i) => {
    if (c > agg.hours[peakHr]) peakHr = i;
  });
  $("contrib-hour-sub").textContent = agg.hours[peakHr] > 0
    ? `Peak UTC hour: ${String(peakHr).padStart(2, "0")}:00 (${fmt(agg.hours[peakHr])} commits)`
    : "Hourly data unavailable for this range";
  agg.hours.forEach((c, h) => {
    const hPct = Math.round((100 * c) / hrMax);
    const hh = String(h).padStart(2, "0");
    hrEl.append(
      el(
        "div",
        {
          class: "contrib-hour-col" + (c > 0 && h === peakHr ? " is-peak" : ""),
          title: `${hh}:00 UTC: ${fmt(c)} commits`,
        },
        el("div", { class: "contrib-hour-fill", style: { height: Math.max(2, hPct * 0.82) + "%" } }),
        el("span", { class: "contrib-hour-lbl", text: h % 6 === 0 ? hh : "" }),
      ),
    );
  });

  // Commit size buckets
  const szEl = $("contrib-sizes");
  szEl.replaceChildren();
  const szTotal = agg.sizes.reduce((s, n) => s + n, 0);
  const szMax = Math.max(1, ...agg.sizes);
  if (szTotal === 0) {
    szEl.append(el("p", { class: "contrib-empty", text: "No non-merge commits in selected range." }));
    return;
  }
  const tones = ["#7ec8ff", "#77e3cb", "#c0b5f2", "#ffb168", "#ff8598"];
  agg.sizes.forEach((count, i) => {
    const w = (100 * count) / szMax;
    szEl.append(
      el(
        "div",
        { class: "contrib-bar-row" },
        el(
          "div",
          { class: "contrib-bar-meta" },
          el("span", { class: "contrib-bar-label", text: SIZE_LABELS[i] }),
          el("span", { class: "contrib-bar-val", text: `${fmt(count)} (${pct(count, szTotal)})` }),
        ),
        el(
          "div",
          { class: "contrib-bar-track" },
          el("div", { class: "contrib-bar-seg", style: { width: w + "%", background: tones[i] } }),
        ),
      ),
    );
  });
}

function renderTable(tbody, tfoot, headRow, authors, totals, state, authorColors, onSelectAuthor) {
  tbody.replaceChildren();
  tfoot.replaceChildren();

  const sorted = [...authors].sort((a, b) => {
    const key = state.sort;
    const dir = state.sortDir === "asc" ? 1 : -1;
    if (key === "author") return dir * a.author.localeCompare(b.author);
    return dir * ((a[key] || 0) - (b[key] || 0)) || a.author.localeCompare(b.author);
  });

  for (const th of headRow.querySelectorAll("th")) {
    const btn = th.querySelector("button[data-sort]");
    if (!btn) continue;
    if (btn.dataset.sort === state.sort) {
      th.setAttribute("aria-sort", state.sortDir === "asc" ? "ascending" : "descending");
      btn.textContent = btn.dataset.label + (state.sortDir === "asc" ? " ▲" : " ▼");
    } else {
      th.removeAttribute("aria-sort");
      btn.textContent = btn.dataset.label;
    }
  }

  for (const a of sorted) {
    const color = authorColors.get(a.author) || "#77e3cb";
    const row = el(
      "tr",
      {},
      el(
        "td",
        {},
        el(
          "button",
          {
            type: "button",
            class: "contrib-author-link",
            onclick: () => onSelectAuthor(state.author === a.author ? "all" : a.author),
          },
          el("span", { class: "contrib-dot", style: { background: color } }),
          a.author,
        ),
      ),
      el("td", { text: fmt(a.commits) }),
      el("td", { text: fmt(a.non_merge_commits) }),
      el("td", { text: fmt(a.merges) }),
      el("td", { class: "contribution-add", text: "+" + fmt(a.additions) }),
      el("td", { class: "contribution-delete", text: "−" + fmt(a.deletions) }),
      el("td", { class: a.net >= 0 ? "contribution-add" : "contribution-delete", text: signed(a.net) }),
      el("td", { text: fmt(a.files) }),
      el("td", { text: fmt(a.active_days) }),
      el("td", { text: fmtDec(a.commits_per_day, 1) }),
      el("td", { text: fmt(a.avg_commit) }),
      el("td", { text: `${a.streak}d` }),
      el("td", { text: a.share.toFixed(1) + "%" }),
    );
    tbody.append(row);
  }

  const totalAvg = totals.non_merge_commits > 0 ? (totals.additions + totals.deletions) / totals.non_merge_commits : 0;
  const totalPerDay = totals.active_days > 0 ? totals.commits / totals.active_days : 0;
  tfoot.append(
    el(
      "tr",
      {},
      el("td", { text: `Total (${sorted.length} contributors)` }),
      el("td", { text: fmt(totals.commits) }),
      el("td", { text: fmt(totals.non_merge_commits) }),
      el("td", { text: fmt(totals.merges) }),
      el("td", { class: "contribution-add", text: "+" + fmt(totals.additions) }),
      el("td", { class: "contribution-delete", text: "−" + fmt(totals.deletions) }),
      el("td", { class: totals.net >= 0 ? "contribution-add" : "contribution-delete", text: signed(totals.net) }),
      el("td", { text: fmt(totals.files) }),
      el("td", { text: fmt(totals.active_days) }),
      el("td", { text: fmtDec(totalPerDay, 1) }),
      el("td", { text: fmt(totalAvg) }),
      el("td", { text: `${totals.streak}d` }),
      el("td", { text: "100.0%" }),
    ),
  );
}

function initFullDashboard(data) {
  const bounds = getRepoBounds(data);
  const authorColors = buildAuthorColors(data);
  const params = new URLSearchParams(window.location.search);

  const validMetrics = new Set(["lines", "net", "commits", "files"]);
  const validGrans = new Set(["daily", "weekly", "cumulative"]);
  const validPresets = new Set(["all", "90", "30", "14", "7", "2", "1"]);

  const state = {
    range: validPresets.has(params.get("range")) ? params.get("range") : "all",
    from: bounds.first,
    to: bounds.last,
    author: params.get("author") || "all",
    metric: validMetrics.has(params.get("metric")) ? params.get("metric") : "lines",
    gran: validGrans.has(params.get("gran")) ? params.get("gran") : "daily",
    areaMode: "lines",
    calMode: "commits",
    showAllMods: false,
    sort: "commits",
    sortDir: "desc",
  };

  const applyPresetDates = (rangeKey) => {
    state.range = rangeKey;
    state.to = bounds.last;
    if (rangeKey === "all") {
      state.from = bounds.first;
    } else {
      const candidate = addDays(bounds.last, -(Number(rangeKey) - 1));
      state.from = candidate < bounds.first ? bounds.first : candidate;
    }
  };

  if (params.get("from") && params.get("to")) {
    const f = params.get("from");
    const t = params.get("to");
    if (/^\d{4}-\d{2}-\d{2}$/.test(f) && /^\d{4}-\d{2}-\d{2}$/.test(t) && f <= t) {
      state.range = "custom";
      state.from = f < bounds.first ? bounds.first : f;
      state.to = t > bounds.last ? bounds.last : t;
    } else {
      applyPresetDates(state.range);
    }
  } else {
    applyPresetDates(state.range);
  }

  const fromInput = $("contrib-from");
  const toInput = $("contrib-to");
  fromInput.min = bounds.first;
  fromInput.max = bounds.last;
  toInput.min = bounds.first;
  toInput.max = bounds.last;

  for (const btn of $("contrib-table-head").querySelectorAll("button[data-sort]")) {
    btn.dataset.label = btn.textContent;
  }

  const syncUrl = () => {
    const next = new URLSearchParams();
    if (state.range === "custom") {
      next.set("from", state.from);
      next.set("to", state.to);
    } else if (state.range !== "all") {
      next.set("range", state.range);
    }
    if (state.author !== "all") next.set("author", state.author);
    if (state.metric !== "lines") next.set("metric", state.metric);
    if (state.gran !== "daily") next.set("gran", state.gran);
    const qs = next.toString();
    const target = window.location.pathname + (qs ? "?" + qs : "") + window.location.hash;
    window.history.replaceState(null, "", target);
  };

  const renderAll = () => {
    fromInput.value = state.from;
    toInput.value = state.to;
    const span = diffDays(state.from, state.to);
    $("contrib-span-badge").textContent = `${span} ${span === 1 ? "day" : "days"} · ${state.from} to ${state.to}`;

    for (const btn of $("contrib-presets").querySelectorAll("button[data-range]")) {
      btn.setAttribute("aria-pressed", btn.dataset.range === state.range ? "true" : "false");
    }
    for (const btn of $("contrib-metric-seg").querySelectorAll("button[data-metric]")) {
      btn.setAttribute("aria-pressed", btn.dataset.metric === state.metric ? "true" : "false");
    }
    for (const btn of $("contrib-gran-seg").querySelectorAll("button[data-gran]")) {
      btn.setAttribute("aria-pressed", btn.dataset.gran === state.gran ? "true" : "false");
    }
    for (const btn of $("contrib-area-mode").querySelectorAll("button[data-mode]")) {
      btn.setAttribute("aria-pressed", btn.dataset.mode === state.areaMode ? "true" : "false");
    }
    for (const btn of $("contrib-cal-mode").querySelectorAll("button[data-mode]")) {
      btn.setAttribute("aria-pressed", btn.dataset.mode === state.calMode ? "true" : "false");
    }

    const agg = aggregateRange(data, state.from, state.to, state.author);
    if (state.author !== "all" && !agg.authorSummaries.some((a) => a.author === state.author)) {
      state.author = "all";
      return renderAll();
    }

    // Author pills
    const pillsWrap = $("contrib-author-pills");
    pillsWrap.replaceChildren();
    const allTotal = agg.authorSummaries.reduce((s, a) => s + a.commits, 0);
    pillsWrap.append(
      el(
        "button",
        {
          type: "button",
          class: "contrib-pill",
          "aria-pressed": state.author === "all" ? "true" : "false",
          onclick: () => {
            state.author = "all";
            renderAll();
          },
        },
        "All contributors",
        el("span", { class: "contrib-count", text: fmt(allTotal) }),
      ),
    );
    const pillsRanked = [...agg.authorSummaries].sort((a, b) => b.commits - a.commits || a.author.localeCompare(b.author));
    for (const a of pillsRanked) {
      pillsWrap.append(
        el(
          "button",
          {
            type: "button",
            class: "contrib-pill",
            "aria-pressed": state.author === a.author ? "true" : "false",
            onclick: () => {
              state.author = state.author === a.author ? "all" : a.author;
              renderAll();
            },
          },
          el("span", { class: "contrib-dot", style: { background: authorColors.get(a.author) } }),
          a.author,
          el("span", { class: "contrib-count", text: fmt(a.commits) }),
        ),
      );
    }

    renderKpiStrip($("contrib-kpis"), agg.totals, false);

    const buckets = buildBuckets(state.from, state.to, agg.allDaysMap, state.gran);
    const scopeText = state.author === "all" ? "All contributors" : state.author;
    $("contrib-timeline-sub").textContent = `${scopeText} · ${buckets.length} ${state.gran === "weekly" ? "weeks" : "days"} shown · Hover or focus any column for exact totals`;
    renderTimeline($("contrib-timeline"), $("contrib-tooltip"), $("contrib-legend"), buckets, state, authorColors, agg.scopedAuthors);

    renderSpotlightCards($("contrib-cards"), agg.authorSummaries, state, authorColors, (author) => {
      state.author = author;
      renderAll();
    });

    $("contrib-areas-sub").textContent = `${scopeText} · Non-merge diffs by directory`;
    renderTripletBars($("contrib-areas"), agg.areas, AREA_LABELS, state.areaMode, null);
    renderTripletBars($("contrib-langs"), agg.langs, LANG_LABELS, state.areaMode, null);

    const modLimit = state.showAllMods ? null : 12;
    const modCount = renderTripletBars($("contrib-mods"), agg.mods, null, state.areaMode, modLimit);
    $("contrib-mods-sub").textContent = `${scopeText} · ${modCount} ${modCount === 1 ? "mod" : "mods"} touched in mods/`;
    const modsToggle = $("contrib-mods-toggle");
    if (modCount > 12) {
      modsToggle.hidden = false;
      modsToggle.textContent = state.showAllMods ? "Show top 12" : `Show all ${modCount}`;
    } else {
      modsToggle.hidden = true;
    }

    renderCalendar($("contrib-calendar"), $("contrib-calendar-sub"), state.from, state.to, agg.allDaysMap, state.calMode);
    renderRhythm(agg);

    const tableRows = state.author === "all" ? agg.authorSummaries : agg.scopedAuthors;
    renderTable(
      $("contrib-table-body"),
      $("contrib-table-foot"),
      $("contrib-table-head"),
      tableRows,
      agg.totals,
      state,
      authorColors,
      (author) => {
        state.author = author;
        renderAll();
      },
    );

    const exportBtn = $("contrib-export-csv");
    exportBtn.disabled = false;
    exportBtn.onclick = () => downloadCsv(tableRows, state.from, state.to);

    syncUrl();
  };

  $("contrib-presets").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-range]");
    if (!btn) return;
    applyPresetDates(btn.dataset.range);
    renderAll();
  });
  fromInput.addEventListener("change", () => {
    if (!fromInput.value) return;
    state.range = "custom";
    state.from = fromInput.value < bounds.first ? bounds.first : fromInput.value;
    if (state.from > state.to) state.to = state.from;
    renderAll();
  });
  toInput.addEventListener("change", () => {
    if (!toInput.value) return;
    state.range = "custom";
    state.to = toInput.value > bounds.last ? bounds.last : toInput.value;
    if (state.to < state.from) state.from = state.to;
    renderAll();
  });
  $("contrib-metric-seg").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-metric]");
    if (!btn) return;
    state.metric = btn.dataset.metric;
    renderAll();
  });
  $("contrib-gran-seg").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-gran]");
    if (!btn) return;
    state.gran = btn.dataset.gran;
    renderAll();
  });
  $("contrib-area-mode").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-mode]");
    if (!btn) return;
    state.areaMode = btn.dataset.mode;
    renderAll();
  });
  $("contrib-cal-mode").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-mode]");
    if (!btn) return;
    state.calMode = btn.dataset.mode;
    renderAll();
  });
  $("contrib-mods-toggle").addEventListener("click", () => {
    state.showAllMods = !state.showAllMods;
    renderAll();
  });
  $("contrib-table-head").addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-sort]");
    if (!btn) return;
    const next = btn.dataset.sort;
    if (state.sort === next) {
      state.sortDir = state.sortDir === "desc" ? "asc" : "desc";
    } else {
      state.sort = next;
      state.sortDir = next === "author" ? "asc" : "desc";
    }
    renderAll();
  });

  $("contrib-status").textContent =
    `Git history through ${data.commit.slice(0, 10)} · ${fmt(data.reachable_commits)} reachable commits · ${bounds.first} to ${bounds.last} · Updated ${new Date(data.generated).toLocaleString()}`;
  $("contrib-app").hidden = false;
  renderAll();
}

function initHomePreview(data) {
  const bounds = getRepoBounds(data);
  const authorColors = buildAuthorColors(data);
  const periodSel = $("contributor-period");
  const fromInput = $("contributor-from");
  const toInput = $("contributor-to");
  const sortSel = $("contributor-sort");

  fromInput.min = bounds.first;
  fromInput.max = bounds.last;
  toInput.min = bounds.first;
  toInput.max = bounds.last;
  fromInput.value = bounds.first;
  toInput.value = bounds.last;

  const setFromPreset = () => {
    const val = periodSel.value;
    toInput.value = bounds.last;
    if (val === "all") {
      fromInput.value = bounds.first;
    } else {
      const candidate = addDays(bounds.last, -(Number(val) - 1));
      fromInput.value = candidate < bounds.first ? bounds.first : candidate;
    }
  };

  const renderHome = () => {
    const fromIso = fromInput.value || bounds.first;
    const toIso = toInput.value || bounds.last;
    const agg = aggregateRange(data, fromIso, toIso, "all");
    const metric = sortSel.value;
    const authors = [...agg.authorSummaries].sort((a, b) => (b[metric] || 0) - (a[metric] || 0) || a.author.localeCompare(b.author));

    renderKpiStrip($("contributor-kpis"), agg.totals, true);

    const tbody = $("contributor-rows");
    tbody.replaceChildren();
    for (const a of authors) {
      const color = authorColors.get(a.author) || "#77e3cb";
      tbody.append(
        el(
          "tr",
          {},
          el(
            "td",
            {},
            el(
              "a",
              { class: "contrib-author-link", href: `contributors.html?author=${encodeURIComponent(a.author)}` },
              el("span", { class: "contrib-dot", style: { background: color } }),
              a.author,
            ),
          ),
          el("td", { text: fmt(a.commits) }),
          el("td", { text: fmt(a.non_merge_commits) }),
          el("td", { class: "contribution-add", text: "+" + fmt(a.additions) }),
          el("td", { class: "contribution-delete", text: "−" + fmt(a.deletions) }),
          el("td", { class: a.net >= 0 ? "contribution-add" : "contribution-delete", text: signed(a.net) }),
          el("td", { text: fmt(a.files) }),
          el("td", { text: fmt(a.active_days) }),
          el("td", { text: a.share.toFixed(1) + "%" }),
        ),
      );
    }

    $("contributor-export").onclick = () => downloadCsv(authors, fromIso, toIso);
  };

  periodSel.addEventListener("change", () => {
    setFromPreset();
    renderHome();
  });
  fromInput.addEventListener("change", () => {
    if (fromInput.value > toInput.value) toInput.value = fromInput.value;
    renderHome();
  });
  toInput.addEventListener("change", () => {
    if (toInput.value < fromInput.value) fromInput.value = toInput.value;
    renderHome();
  });
  sortSel.addEventListener("change", renderHome);

  $("contributor-status").textContent =
    `Git history through ${data.commit.slice(0, 10)} · ${fmt(data.reachable_commits)} reachable commits (${bounds.first} to ${bounds.last})`;
  $("contributor-controls").hidden = false;
  renderHome();
}

async function load() {
  const fullRoot = $("contrib-dashboard");
  const homeRoot = $("contributor-controls");
  const statusEl = fullRoot ? $("contrib-status") : $("contributor-status");
  if (!fullRoot && !homeRoot) return;
  try {
    const response = await fetch("contributors.json", { cache: "no-cache" });
    if (!response.ok) throw Error("HTTP " + response.status);
    const data = await response.json();
    if (data.schema !== 1 || !Array.isArray(data.authors)) throw Error("Unsupported contributor feed");
    if (fullRoot) initFullDashboard(data);
    else initHomePreview(data);
  } catch (error) {
    if (statusEl) {
      statusEl.textContent = "Contributor statistics are unavailable in this site build. The Git history has not been changed.";
    }
  }
}

load();
