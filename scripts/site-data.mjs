// Builds site/data.js for the progress page from the backlog, tests, benchmarks and GitHub.
//   node scripts/site-data.mjs [--root <repo>] [--out site/data.js]
// GITHUB_TOKEN (or GH_TOKEN) raises the API rate limit; without it the GitHub sections are empty.

import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const arg = (name, fallback) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : fallback;
};
const root = resolve(arg("--root", "."));
const out = resolve(arg("--out", join(root, "site", "data.js")));
const repo = process.env.GITHUB_REPOSITORY ?? "devmogged/moddedMC-rust";
const token = process.env.GITHUB_TOKEN ?? process.env.GH_TOKEN ?? "";
const DAY = 86_400_000;
const now = Date.now();

const read = (path) => readFileSync(join(root, path), "utf8").replace(/\r\n/g, "\n");

// Backlog tables: every "## Section" with a markdown table becomes a list of rows.
function parseBacklog(text) {
  const sections = [];
  let section = null;
  for (const line of text.split("\n")) {
    const heading = line.match(/^## (.+)/);
    if (heading) {
      section = { title: heading[1].trim(), header: null, rows: [] };
      sections.push(section);
      continue;
    }
    if (!section || !line.startsWith("|")) continue;
    const cells = line.slice(1, line.trimEnd().endsWith("|") ? line.trimEnd().length - 1 : undefined).split(" | ").map((c) => c.trim().replace(/^\|\s*|\s*\|$/g, ""));
    if (cells.every((c) => /^:?-+:?$/.test(c))) continue;
    if (!section.header) section.header = cells;
    else section.rows.push(cells);
  }
  return sections.filter((s) => s.rows.length);
}

const plain = (cell = "") => cell.replace(/\[([^\]]+)\]\([^)]+\)/g, "$1").trim();
function state(status) {
  const s = status.toLowerCase();
  // Status cells are prose ("doing (#34)", "in progress"), as in scripts/port-progress.py.
  if (s.startsWith("done")) return "done";
  if (!s || s.startsWith("todo") || s.startsWith("not started")) return "todo";
  return "doing";
}
const issueOf = (text) => Number(text.match(/#(\d+)/)?.[1]) || null;
const whoOf = (status) => status.match(/^doing \(([^,)#]+)/i)?.[1]?.trim() ?? null;

const backlog = parseBacklog(read("docs/BACKLOG.md"));
const asOf = read("docs/BACKLOG.md").match(/Evidence snapshot: (\d{4}-\d{2}-\d{2})/)?.[1] ?? null;
const areas = [];
let ports = [];
for (const section of backlog) {
  if (section.title === "Ports") {
    ports = section.rows.map(([name, owner, status, remaining]) => ({
      name: plain(name),
      owner: plain(owner),
      state: state(plain(status)),
      status: plain(status),
      who: whoOf(plain(status)),
      issue: issueOf(status),
      remaining: plain(remaining),
    }));
  } else if (section.header?.[0]?.startsWith("ID")) {
    areas.push({
      title: section.title,
      rows: section.rows.map(([scope, status, remaining]) => {
        const id = plain(scope).match(/^([A-Z]\d+)\s+(.*)$/);
        return {
          id: id?.[1] ?? "",
          name: id?.[2] ?? plain(scope),
          state: state(plain(status)),
          status: plain(status),
          who: whoOf(plain(status)),
          issue: issueOf(status) ?? issueOf(remaining),
          remaining: plain(remaining),
        };
      }),
    });
  }
}

// Scenario counts from the tracked tree.
function countFiles(dir, ext) {
  const full = join(root, dir);
  if (!existsSync(full)) return 0;
  let n = 0;
  for (const entry of readdirSync(full, { withFileTypes: true })) {
    if (entry.isDirectory()) n += countFiles(join(dir, entry.name), ext);
    else if (entry.name.endsWith(ext)) n += 1;
  }
  return n;
}
const mods = existsSync(join(root, "mods")) ? readdirSync(join(root, "mods"), { withFileTypes: true }).filter((d) => d.isDirectory()).length : 0;

let commit = process.env.GITHUB_SHA ?? "";
try {
  commit ||= execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).trim();
} catch {}

// Keep the recorded suites available when the optional Actions feeds cannot be read.
const perfPath = resolve(arg("--perf", join(root, "docs/perf.json")));
const perf = existsSync(perfPath) ? JSON.parse(readFileSync(perfPath, "utf8")) : { benchmarks: [] };

async function gh(path) {
  if (!token) return null;
  for (let attempt = 0; attempt < 4; attempt++) {
    const res = await fetch(`https://api.github.com/${path}`, {
      headers: { authorization: `Bearer ${token}`, accept: "application/vnd.github+json", "user-agent": "moddedmc-progress-site" },
    });
    if (res.status === 202) {
      await new Promise((r) => setTimeout(r, 3000));
      continue;
    }
    if (!res.ok) throw new Error(`${path}: ${res.status}`);
    return res.json();
  }
  return null;
}
async function pages(path, keep, max = 10) {
  const all = [];
  for (let page = 1; page <= max; page++) {
    const batch = await gh(`${path}${path.includes("?") ? "&" : "?"}per_page=100&page=${page}`);
    if (!batch?.length) break;
    const kept = batch.filter(keep.filter);
    all.push(...kept);
    if (keep.stop?.(batch)) break;
  }
  return all;
}

const github = { openPrs: [], merged: [], closedIssues: [], openIssues: null, commitsByDay: [] };
try {
  const info = await gh(`repos/${repo}`);
  github.openPrs = (await pages(`repos/${repo}/pulls?state=open`, { filter: () => true }, 3)).map((p) => ({
    number: p.number,
    title: p.title,
    author: p.user?.login,
    draft: p.draft,
    updated: p.updated_at,
    created: p.created_at,
  }));
  if (info) github.openIssues = info.open_issues_count - github.openPrs.length;
  // The newest merges for the list; totals come from search, which counts without paging.
  // A week of merges: the list shows the newest, the per-mod ledger counts them by commit scope.
  github.merged = (
    await pages(`repos/${repo}/pulls?state=closed&sort=updated&direction=desc`, {
      filter: (p) => p.merged_at && Date.parse(p.merged_at) > now - 7 * DAY,
      stop: (batch) => Date.parse(batch.at(-1).updated_at) < now - 7 * DAY,
    })
  )
    .map((p) => ({ number: p.number, title: p.title, author: p.user?.login, merged: p.merged_at }))
    .sort((a, b) => Date.parse(b.merged) - Date.parse(a.merged));
  const count = async (q) => (await gh(`search/issues?per_page=1&q=${encodeURIComponent(`repo:${repo} ${q}`)}`))?.total_count ?? null;
  const since = (days) => new Date(now - days * DAY).toISOString().slice(0, 10);
  github.counts = {
    merged7: await count(`is:pr is:merged merged:>=${since(7)}`),
    merged30: await count(`is:pr is:merged merged:>=${since(30)}`),
    closed7: await count(`is:issue is:closed reason:completed closed:>=${since(7)}`),
    closedAll: await count("is:issue is:closed reason:completed"),
    mergedAll: await count("is:pr is:merged"),
  };
  github.closedIssues = (
    await pages(`repos/${repo}/issues?state=closed&sort=updated&direction=desc&since=${new Date(now - 14 * DAY).toISOString()}`, {
      filter: (i) => !i.pull_request && i.state_reason !== "not_planned" && Date.parse(i.closed_at) > now - 14 * DAY,
    }, 5)
  )
    .map((i) => ({ number: i.number, title: i.title, closed: i.closed_at }))
    .sort((a, b) => Date.parse(b.closed) - Date.parse(a.closed));
  const weeks = await gh(`repos/${repo}/stats/commit_activity`);
  if (Array.isArray(weeks)) {
    github.commitsByDay = weeks.flatMap((w) => w.days.map((count, d) => ({ day: new Date((w.week + d * 86400) * 1000).toISOString().slice(0, 10), count })));
  }
} catch (error) {
  console.error(`GitHub data incomplete: ${error.message}`);
}

// Commits per day on the default branch for the last 30 days, oldest first.
const activity = [];
for (let i = 29; i >= 0; i--) {
  const day = new Date(now - i * DAY).toISOString().slice(0, 10);
  activity.push({ day, commits: github.commitsByDay.find((d) => d.day === day)?.count ?? null });
}
const tally = (rows) => ({
  done: rows.filter((r) => r.state === "done").length,
  doing: rows.filter((r) => r.state === "doing").length,
  todo: rows.filter((r) => r.state === "todo").length,
  total: rows.length,
});

const data = {
  generated: new Date(now).toISOString(),
  repo,
  commit,
  backlogAsOf: asOf,
  totals: {
    ports: tally(ports),
    areas: tally(areas.flatMap((a) => a.rows)),
    mods,
    scenarios: { bot: countFiles("tests/scenarios", ".txt"), client: countFiles("tests/client", ".txt"), bench: countFiles("tests/bench", ".txt") },
    openIssues: github.openIssues,
    openPrs: token ? github.openPrs.length : null,
    ...github.counts,
    commits7: github.commitsByDay.length ? activity.slice(-7).reduce((n, d) => n + (d.commits ?? 0), 0) : null,
  },
  ports,
  areas,
  openPrs: github.openPrs,
  merged: github.merged.slice(0, 30),
  mergedWeek: github.merged.map((p) => ({ title: p.title, merged: p.merged })),
  closedIssues: github.closedIssues.slice(0, 30),
  activity,
  perf: perf.benchmarks ?? [],
  perfSuites: perf.suites ?? [],
};
writeFileSync(out, `window.PROGRESS = ${JSON.stringify(data)};\n`);
console.log(`wrote ${out}: ${ports.length} ports, ${data.totals.areas.total} areas, ${github.openPrs.length} open PRs`);
