// Shared by the Performance table and the README. Never join results from different runs.
export const subjects = ["java", "main", "previous"];
export const packs = { none: "No mods", create: "Create", full: "Full pack", mods: "By mod" };
export const metrics = {
  boot_fresh_s: ["Fresh start", "s"],
  boot_restart_s: ["Restart", "s"],
  join_s: ["Time to join", "s"],
  join_bytes: ["Join download", "B"],
  tick_mean_ms: ["Mean tick", "ms"],
  tick_p50_ms: ["Median tick", "ms"],
  tick_p95_ms: ["95th percentile tick", "ms"],
  tick_p99_ms: ["99th percentile tick", "ms"],
  tick_max_ms: ["Longest tick", "ms"],
  tps: ["Ticks per second", "TPS"],
  cpu_pct_of_core: ["CPU use", "%"],
  cpu_seconds: ["CPU time", "s"],
  steady_rss_mb: ["Steady memory", "MiB"],
  steady_private_mb: ["Private memory", "MiB"],
  peak_rss_mb: ["Peak memory", "MiB"],
  wire_kib_per_min_per_player: ["Traffic per player", "KiB/min"],
  loaded_chunks: ["Loaded chunks", ""],
  stored_chunks: ["Saved chunks", ""],
  storage_mb: ["World on disk", "MiB"],
  bytes_per_chunk: ["Storage per chunk", "B"],
  warn_lines: ["Warnings", ""],
  error_lines: ["Errors", ""],
};
const scenarios = {
  "perf-boot": "Startup",
  "perf-idle": "Empty server",
  "suite/idle-player": "1 idle player",
  "suite/explore-1": "1 explorer",
  "suite/explore-5": "5 explorers",
  "suite/explore-10": "10 explorers",
  "lag-item-flood": "Item flood",
  "lag-mob-farm": "Mob farm",
  "lag-redstone-clocks": "Redstone clocks",
  "lag-pistons": "Pistons",
  "lag-villagers": "Villagers",
  "ci-perf-gate": "Item flood · 30 s",
  "p1-create-factory-304": "304-block factory",
  "p1-create-train-10": "10 train carriages",
  "p1-create-windmill-1000": "1,000-block windmill",
  "p1-create-shafts": "256 shafts",
};
const boot = "perf-boot";
const idle = "suite/idle-player";
const isStart = (key) => key.startsWith("boot_");
const sha = (value) => typeof value === "string" && /^[0-9a-f]{40}$/.test(value);
const isMod = (set) => set.startsWith("mod/");
const belongs = (r, pack) => pack === "mods" ? isMod(r.set) || (r.set === "create" && [boot, idle].includes(r.scenario)) : r.set === pack;
const name = (id) => scenarios[id] ?? id;

function validRun(run) {
  if (!sha(run?.commit) || !Number.isFinite(Date.parse(run.date))
      || !Array.isArray(run.results) || !run.results.length) return false;
  const ref = run.reference;
  if (ref) {
    if (!sha(ref.commit) || ref.commit === run.commit || (ref.main && ref.main !== run.commit)
        || !Array.isArray(ref.merges) || ref.merges.length !== 10
        || !ref.merges.every((m) => Number.isSafeInteger(m?.pr) && m.pr > 0 && sha(m.commit))
        || new Set(ref.merges.map((m) => m.pr)).size !== 10
        || new Set(ref.merges.map((m) => m.commit).concat(ref.commit)).size !== 11) return false;
  }
  const keys = new Set();
  for (const r of run.results) {
    if (typeof r?.scenario !== "string" || typeof r.set !== "string" || typeof r.ok !== "boolean"
        || (ref ? !subjects.includes(r.subject) : (r.subject ?? "main") !== "main")
        || (r.subject === "java" && r.set !== "none")) return false;
    const key = [r.subject ?? "main", r.set, r.scenario].join("|");
    if (keys.has(key)) return false;
    keys.add(key);
  }
  return true;
}

export function suites(feed, saved = []) {
  const runs = feed?.schema === 1 && Array.isArray(feed.runs) ? feed.runs : [];
  return [...runs, ...saved].filter(validRun).sort((a, b) => Date.parse(b.date) - Date.parse(a.date));
}

// An interrupted attempt belongs in the run history but cannot replace an actual comparison.
export function hasComparison(run) {
  return !!run.reference && rowsFor(run, "none").some((r) => r.values.every(Number.isFinite));
}

export function availablePacks(run) {
  return Object.keys(packs).filter((pack) => run.results.some((r) => pack === "mods" ? isMod(r.set) : r.set === pack));
}

export function availableMetrics(run, pack) {
  return Object.keys(metrics).filter((key) => run.results.some((r) =>
    belongs(r, pack) && r.ok && Number.isFinite(r.metrics?.[key])
    && (pack !== "mods" || r.scenario === (isStart(key) ? boot : idle))));
}

// Java has no mod loader. For shared vanilla workloads its unmodded numbers stay
// visible as context. Mod-only scenarios have no Java measurement.
function readings(run, set, scenario) {
  return subjects.map((role) => run.results.find((r) => (r.subject ?? "main") === role
    && r.set === (role === "java" ? "none" : set) && r.scenario === scenario));
}

function row(entries, key, label, group, id) {
  const values = entries.map((r) => r?.ok && Number.isFinite(r.metrics?.[key]) ? r.metrics[key] : null);
  return { key, label, group, id, values, entries };
}

export function rowsFor(run, pack, metric = "") {
  const rows = [];
  const data = run.results.filter((r) => belongs(r, pack));
  const ids = [...new Set(data.map((r) => pack === "mods" ? r.set : r.scenario))];
  if (pack === "mods") ids.sort();
  for (const id of ids) {
    const set = pack === "mods" ? id : pack;
    const scenario = pack === "mods" ? (isStart(metric) ? boot : idle) : id;
    const entries = readings(run, set, scenario);
    if (scenario === boot && !metric) {
      for (const key of ["boot_fresh_s", "boot_restart_s"]) {
        rows.push(row(entries, key, metrics[key][0], "Startup · time to ready", key));
      }
      continue;
    }
    const key = metric || "tick_mean_ms";
    const label = isMod(id) ? id.slice(4) : name(id);
    let group = metric ? metrics[metric][0] : "Mean tick time";
    if (pack === "mods") group += scenario === boot ? " · startup" : " · 1 idle player";
    const item = row(entries, key, label, group, id);
    if (item.values.some(Number.isFinite) || (!metric && entries.some((r) => r && !r.ok))) rows.push(item);
  }
  return rows;
}

export function detailRows(item) {
  // In the overview the other startup time already has its own row.
  return Object.entries(metrics).filter(([key]) => key !== item.key && !(item.id === item.key && isStart(key)))
    .map(([key, [label]]) => row(item.entries, key, label))
    .filter((detail) => detail.values.some(Number.isFinite));
}

export function failures(run, pack) {
  const groups = new Map();
  for (const r of run.results.filter((r) => !r.ok && belongs(r, pack))) {
    const reason = String(r.error || "No measurement was returned.").split(" See ")[0];
    const match = reason.match(/(\d+) archives, reports: ([\d, ]+)\)/);
    let text = reason;
    if (match) {
      const counts = [...new Set(match[2].split(",").map((n) => n.trim()))];
      const failed = reason.match(/Registration failed for ([a-z0-9_., -]+)\./i)?.[1];
      text = `Only ${counts.join(" and ")} of ${match[1]} mods loaded.`;
      if (failed) text += ` Registration failed for ${failed}.`;
    }
    const role = r.subject ?? "main";
    const key = role + text;
    if (!groups.has(key)) groups.set(key, { text, role, names: [] });
    groups.get(key).names.push(`${isMod(r.set) ? r.set.slice(4) + " · " : ""}${name(r.scenario)}`);
  }
  return [...groups.values()];
}

export function display(value, key) {
  if (!Number.isFinite(value)) return "—";
  const unit = metrics[key][1];
  const ms = unit === "s" && value < 1;
  const n = ms ? value * 1000 : value;
  const digits = Math.abs(n) >= 1000 ? 1 : Math.abs(n) >= 1 ? 2 : 4;
  const formatted = n !== 0 && Math.abs(n) < 0.0001 ? "<0.0001"
    : n.toLocaleString("en-US", { maximumFractionDigits: digits });
  return formatted + (ms ? " ms" : unit && unit !== "%" ? " " + unit : unit);
}
