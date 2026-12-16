// Shared by the Performance table and the README. Never join results from different runs.
export const escapeText = (value) => String(value ?? "").replace(/[&<>"']/g, (c) =>
  ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

export const subjects = ["java", "main", "previous"];
export const packs = { none: "No mods", create: "Create", full: "Full pack", mods: "Individual mods" };
export const metrics = {
  boot_fresh_s: ["Fresh start", "s"],
  boot_restart_s: ["Restart", "s"],
  join_s: ["Time to join", "s"],
  join_bytes: ["Join download", "B"],
  tick_mean_ms: ["Mean tick", "ms"],
  tick_p50_ms: ["Median tick", "ms"],
  tick_p95_ms: ["Tick p95", "ms"],
  tick_p99_ms: ["Tick p99", "ms"],
  tick_max_ms: ["Longest tick", "ms"],
  tps: ["Ticks per second", "TPS"],
  timed_ticks: ["Ticks timed individually", ""],
  cpu_pct_of_core: ["CPU use · one core = 100%", "%"],
  cpu_seconds: ["CPU time", "s"],
  steady_rss_mb: ["Steady memory", "MiB"],
  steady_private_mb: ["Private memory", "MiB"],
  peak_rss_mb: ["Peak memory", "MiB"],
  wire_kib_per_min_per_player: ["Traffic per player", "KiB/min"],
  loaded_chunks: ["Loaded chunks", ""],
  stored_chunks: ["Saved chunks", ""],
  storage_mb: ["World on disk", "MiB"],
  bytes_per_chunk: ["Storage per chunk", "B"],
  end_items: ["Items at end", ""],
  end_xp_orbs: ["XP orbs at end", ""],
  end_perf_mobs: ["Tagged mobs at end", ""],
  warn_lines: ["Warning log lines", ""],
  error_lines: ["Error log lines", ""],
};
const scenarios = {
  "perf-boot": "Startup",
  "perf-idle": "Empty server",
  "suite/idle-player": "1 idle player",
  "suite/explore-1": "1 explorer",
  "suite/explore-5": "5 explorers",
  "suite/explore-10": "10 explorers",
  "lag-item-flood": "Item flood · 60 s",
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
const sha = (value) => typeof value === "string" && /^[0-9a-f]{40}$/.test(value);
const isMod = (set) => set.startsWith("mod/");
const name = (id) => scenarios[id] ?? id;

function validRun(run) {
  if (!sha(run?.commit) || !Number.isFinite(Date.parse(run.date)) || !run.reference
      || !run.runner || !run.settings || !run.mods || !/^\d+\.\d+(?:\.\d+)?$/.test(run.java_version)
      || !Array.isArray(run.results) || !run.results.length) return false;
  const ref = run.reference;
  if (!sha(ref.commit) || ref.commit === run.commit || (ref.main && ref.main !== run.commit)
      || !Array.isArray(ref.merges) || ref.merges.length !== 10
      || !ref.merges.every((m) => Number.isSafeInteger(m?.pr) && m.pr > 0 && sha(m.commit))
      || new Set(ref.merges.map((m) => m.pr)).size !== 10
      || new Set(ref.merges.map((m) => m.commit).concat(ref.commit)).size !== 11) return false;
  const keys = new Set();
  for (const r of run.results) {
    if (typeof r?.scenario !== "string" || typeof r.set !== "string" || typeof r.ok !== "boolean"
        || !subjects.includes(r.subject) || !(["none", "create", "full"].includes(r.set) || /^mod\/[a-z0-9_.-]+$/.test(r.set))
        || (r.subject === "java" && r.set !== "none")) return false;
    const key = [r.subject, r.set, r.scenario].join("|");
    if (keys.has(key)) return false;
    keys.add(key);
  }
  return true;
}

export function measured(run) {
  const start = new Date(run.date).toISOString();
  const end = run.ten_player_at ?? run.followup_at;
  if (end) return `${start.slice(0, 10)} to ${new Date(end).toISOString().slice(0, 10)} UTC`;
  return start.slice(0, 16).replace("T", " ") + " UTC";
}

export function suites(feed, saved = []) {
  const runs = feed?.schema === 1 && Array.isArray(feed.runs) ? feed.runs : [];
  return [...runs, ...(Array.isArray(saved) ? saved : [])].filter(validRun).sort((a, b) => Date.parse(b.date) - Date.parse(a.date));
}

// Java has no mod loader. For shared vanilla workloads its unmodded numbers stay
// visible as context. Mod-only scenarios have no Java measurement.
function readings(run, set, scenario) {
  return subjects.map((role) => run.results.find((r) => r.subject === role
    && r.set === (role === "java" ? "none" : set) && r.scenario === scenario));
}

function row(entries, key, group) {
  const values = entries.map((r) => r?.ok && Number.isFinite(r.metrics?.[key]) ? r.metrics[key] : null);
  return { key, label: metrics[key][0], group, values, entries };
}

// Take one intact run per workload. A previous, dated mod sweep remains selectable
// when a newer CI job measured only the shared workloads.
export function hasComparison(run) {
  return !!run.reference && run.results.some((r) => r.subject === "java" && r.ok &&
    Object.keys(r.metrics ?? {}).some((key) => (key === "tick_mean_ms" || key === "boot_restart_s") &&
      readings(run, "none", r.scenario).every((e) => e?.ok && Number.isFinite(e.metrics?.[key]))));
}

export function workloads(runs) {
  const choices = new Map();
  for (const run of runs.filter(hasComparison)) {
    for (const { set, scenario } of run.results) {
      if (scenario === boot && isMod(set) && run.results.some((r) => r.set === set && r.scenario !== boot)) continue;
      const id = set + "/" + scenario;
      if (choices.has(id)) continue;
      const entries = readings(run, set, scenario);
      if (!entries[1] && !entries[2]) continue;
      const group = isMod(set) ? "mods" : set;
      const label = isMod(set) ? set.slice(4) : name(scenario);
      choices.set(id, { id, group, label, run, entries, set, scenario, startup: readings(run, set, boot) });
    }
  }
  return [...choices.values()];
}

export function defaultWorkload(options) {
  return options.find((o) => o.set === "none" && o.scenario === idle) ?? options[0];
}

const sections = [
  ["Startup", ["boot_fresh_s", "boot_restart_s"]],
  ["Gameplay", ["join_s", "tick_mean_ms", "tick_p50_ms", "tick_p95_ms", "tick_p99_ms", "tick_max_ms", "tps"]],
  ["Resources", ["cpu_pct_of_core", "cpu_seconds", "steady_rss_mb", "steady_private_mb", "peak_rss_mb"]],
  ["Network and storage", ["join_bytes", "wire_kib_per_min_per_player", "storage_mb", "loaded_chunks", "stored_chunks", "bytes_per_chunk"]],
  ["Test counts", ["timed_ticks", "end_items", "end_xp_orbs", "end_perf_mobs", "warn_lines", "error_lines"]],
];

export function metricRows(choice) {
  const rows = [];
  for (const [group, keys] of sections) {
    for (const key of keys) {
      const entries = key.startsWith("boot_") ? choice.startup : choice.entries;
      const item = row(entries, key, group);
      if (item.values.some(Number.isFinite)) rows.push(item);
    }
  }
  return rows;
}

export function change(item) {
  const [, main, previous] = item.values;
  if (![main, previous].every(Number.isFinite)) return null;
  const delta = main - previous;
  const sign = delta > 0 ? "+" : delta < 0 ? "−" : "";
  const magnitude = Math.abs(delta);
  const amount = item.key === "cpu_pct_of_core"
    ? display(magnitude, item.key).replace("%", " pp") : display(magnitude, item.key);
  const ratio = previous ? 100 * magnitude / previous : null;
  const percent = ratio === null ? null : delta === 0 ? "0%" : ratio < 0.05 ? "<0.1%" :
    sign + ratio.toLocaleString("en-US", { maximumFractionDigits: 1 }) + "%";
  return { percent, amount: amount.startsWith("<") ? amount : sign + amount, delta };
}

export function differentEndCounts(item) {
  return ["end_items", "end_xp_orbs", "end_perf_mobs"].some((key) =>
    new Set(item.entries.map((entry) => entry?.ok && entry.metrics?.[key]).filter(Number.isFinite)).size > 1);
}

export function failures(entries) {
  const groups = new Map();
  for (const r of entries.filter((r) => !r.ok)) {
    const reason = String(r.error || "No measurement was returned.").split(" See ")[0];
    const match = reason.match(/(\d+) archives, reports: ([\d, ]*)\)/);
    let text = reason;
    if (match) {
      const counts = [...new Set(match[2].split(",").map((n) => n.trim()).filter((n) => n && n !== match[1]))];
      const failed = reason.match(/Registration failed for ([a-z0-9_., -]+)\./i)?.[1];
      text = counts.length ? `Only ${counts.join(" and ")} of ${match[1]} mods loaded.`
        : "A launch did not confirm the number of loaded mods.";
      if (failed) text += ` Registration failed for ${failed}.`;
    }
    const role = r.subject;
    const key = role + text;
    if (!groups.has(key)) groups.set(key, { text, role, names: [] });
    groups.get(key).names.push(`${isMod(r.set) ? r.set.slice(4) + " · " : ""}${name(r.scenario)}`);
  }
  const messages = [];
  for (const { text, role, names } of groups.values()) {
    const same = messages.find((m) => m.text === text && m.names.join() === names.join());
    if (same) same.roles.push(role);
    else messages.push({ text, roles: [role], names });
  }
  return messages;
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
