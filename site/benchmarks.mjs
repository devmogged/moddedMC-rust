// Pages and the README must select the same completed comparison.
export const escapeText = (value) => String(value ?? "").replace(/[&<>"']/g, (c) =>
  ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

export const number = (v) => v.toLocaleString("en-US", { maximumFractionDigits: 4 });
export const percent = (value, base) => {
  if (!base) return "—";
  const delta = (value - base) * 100 / base;
  return `${delta > 0 ? "+" : ""}${delta.toFixed(1)}%`;
};
export const width = (value, other) => 100 * value / (Math.max(value, other) || 1);
const validDate = (v) => typeof v === "string" && Number.isFinite(Date.parse(v));
const sha = (v) => typeof v === "string" && /^[0-9a-f]{7,40}$/i.test(v);
const list = (v) => Array.isArray(v) ? v : [];

export function comparisons(feed) {
  if (feed?.schema !== 1 || !validDate(feed.generated_at)) return [];
  const results = [];
  for (const run of list(feed.runs)) {
    if (!run || !validDate(run.completed_at) || !sha(run.sha) || !sha(run.base_sha)
        || !Number.isSafeInteger(run.pr) || run.pr < 1
        || !/^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/actions\/runs\/\d+\/?$/.test(run.url)) continue;
    for (const scenario of list(run.scenarios)) {
      if (typeof scenario?.name !== "string") continue;
      const metrics = list(scenario.metrics).filter((m) =>
        typeof m?.name === "string" && typeof m.unit === "string"
        && [m.base, m.head].every((v) => Number.isFinite(v) && v >= 0));
      if (metrics.length) results.push({
        name: scenario.name, metrics, pr: run.pr, date: new Date(run.completed_at).toISOString(),
        url: run.url, sha: run.sha, base: run.base_sha, pairs: Number.isSafeInteger(run.pairs) ? run.pairs : null,
        merged: sha(run.merged_sha) ? run.merged_sha : null,
      });
    }
  }
  return results.sort((a, b) => b.date.localeCompare(a.date));
}

// Only use documented CI tables with one explicit base/candidate pair for the same PR.
export function recorded(benchmarks) {
  for (const b of [...benchmarks].reverse()) {
    if (!b.id.startsWith("ci-perf-gate-item-flood") || b.rows.length !== 2) continue;
    const [base, head] = b.rows;
    const pr = base[0].match(/^#(\d+) Base$/)?.[1];
    if (!pr || !head[0].startsWith(`#${pr} PR`)) continue;
    const metrics = b.columns.flatMap((column, i) => {
      const match = column.match(/^(.+) \((.+)\)$/);
      return match && Number.isFinite(base[i]) && Number.isFinite(head[i])
        ? [{ name: match[1], unit: match[2], base: base[i], head: head[i] }] : [];
    });
    if (metrics.length) return { name: "CI item flood", date: b.date, pr, url: b.source, metrics, recorded: true };
  }
}
