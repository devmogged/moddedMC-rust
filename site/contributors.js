// The independent feed is generated from Git, not the GitHub Insights statistics API.
const $ = (id) => document.getElementById(id);
const fmt = (n) => n.toLocaleString("en-US");
const signed = (n) => (n > 0 ? "+" : "") + fmt(n);
const keys = ["commits", "non_merge_commits", "additions", "deletions"];
const blank = () => Object.fromEntries(keys.map((key) => [key, 0]));
const sum = (days) => days.reduce((total, day) => {
  for (const key of keys) total[key] += day[key];
  return total;
}, blank());
const cell = (row, value, cls) => {
  const td = document.createElement("td");
  td.textContent = value;
  if (cls) td.className = cls;
  row.append(td);
};
function render(data) {
  const end = new Date(data.generated);
  const period = $("contributor-period").value;
  const start = new Date(end);
  if (period !== "all") start.setUTCDate(start.getUTCDate() - Number(period) + 1);
  const min = period === "all" ? "" : start.toISOString().slice(0, 10);
  const authors = data.authors.map((a) => {
    const days = a.days.filter((d) => d.day >= min);
    return { author: a.author, days, ...sum(days) };
  }).filter((a) => a.commits > 0);
  const metric = $("contributor-sort").value;
  authors.sort((a, b) => b[metric] - a[metric] || a.author.localeCompare(b.author));
  const tbody = $("contributor-rows");
  tbody.replaceChildren();
  for (const a of authors) {
    const row = document.createElement("tr");
    cell(row, a.author);
    cell(row, fmt(a.commits));
    cell(row, fmt(a.non_merge_commits));
    cell(row, "+" + fmt(a.additions), "contribution-add");
    cell(row, "−" + fmt(a.deletions), "contribution-delete");
    cell(row, signed(a.additions - a.deletions));
    tbody.append(row);
  }
  const total = sum(authors);
  $("contributor-summary").textContent = fmt(total.commits) + " commits · +" + fmt(total.additions) + " / −" + fmt(total.deletions) + " text lines";
  const picker = $("contributor-author");
  const selected = picker.value;
  picker.replaceChildren(new Option("All contributors", "all"), ...authors.map((a) => new Option(a.author, a.author)));
  if ([...picker.options].some((o) => o.value === selected)) picker.value = selected;
  const active = authors.filter((a) => picker.value === "all" || a.author === picker.value);
  const byDay = new Map();
  for (const a of active) for (const d of a.days) {
    const day = byDay.get(d.day) || blank();
    for (const key of keys) day[key] += d[key];
    byDay.set(d.day, day);
  }
  const weeks = new Map();
  for (const [day, values] of [...byDay].sort(([a], [b]) => a.localeCompare(b))) {
    const date = new Date(day + "T00:00:00Z");
    date.setUTCDate(date.getUTCDate() - date.getUTCDay());
    const label = date.toISOString().slice(0, 10);
    const week = weeks.get(label) || blank();
    for (const key of keys) week[key] += values[key];
    weeks.set(label, week);
  }
  const chart = $("contributor-weeks");
  chart.replaceChildren();
  const max = Math.max(1, ...[...weeks.values()].flatMap((w) => [w.additions, w.deletions]));
  for (const [day, week] of weeks) {
    const row = document.createElement("div");
    row.className = "contribution-week";
    const label = document.createElement("span");
    label.textContent = day;
    const bars = document.createElement("div");
    for (const [key, sign] of [["additions", "+"], ["deletions", "−"]]) {
      const bar = document.createElement("div");
      bar.className = "contribution-bar " + (key === "additions" ? "contribution-add" : "contribution-delete");
      bar.style.width = 100 * week[key] / max + "%";
      bar.title = sign + fmt(week[key]);
      bars.append(bar);
    }
    const value = document.createElement("span");
    value.textContent = "+" + fmt(week.additions) + " / −" + fmt(week.deletions);
    row.append(label, bars, value);
    chart.append(row);
  }
  $("contributor-export").onclick = () => {
    // Author names originate in Git commits; do not export them as spreadsheet formulas.
    const quote = (s) => {
      const safe = /^[\s]*[=+@-]/.test(s) ? "'" + s : String(s);
      return '"' + safe.replace(/"/g, '""') + '"';
    };
    const csv = ["Contributor,Commits,Non-merge commits,Additions,Deletions,Net",
      ...authors.map((a) => [quote(a.author), a.commits, a.non_merge_commits, a.additions, a.deletions, a.additions - a.deletions].join(","))
    ].join("\r\n");
    const url = URL.createObjectURL(new Blob([csv], {type: "text/csv;charset=utf-8"}));
    const link = document.createElement("a");
    link.href = url;
    link.download = "moddedMC-rust-contributors.csv";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };
}
async function load() {
  try {
    const response = await fetch("contributors.json", {cache: "no-cache"});
    if (!response.ok) throw Error("HTTP " + response.status);
    const data = await response.json();
    if (data.schema !== 1 || !Array.isArray(data.authors)) throw Error("Unsupported contributor feed");
    $("contributor-status").textContent = "Git history through " + data.commit.slice(0, 10) + " · " + new Date(data.generated).toLocaleString() + " · " + fmt(data.reachable_commits) + " reachable commits";
    for (const id of ["contributor-period", "contributor-sort", "contributor-author"]) $(id).addEventListener("change", () => render(data));
    $("contributor-controls").hidden = false;
    render(data);
  } catch (error) {
    $("contributor-status").textContent = "Contributor statistics are unavailable in this site build. The Git history has not been changed.";
  }
}
load();
