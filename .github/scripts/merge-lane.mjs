// Classifies a PR into a merge lane from its changed paths (.github/workflows/merge-lane.yml).
//   caution: shared authority, contracts, saves, protocol, gates and release. The coordinator
//            reviews the current head (label `reviewed`, removed on every push) before it merges.
//   visual:  client-visible assets and real-client tests; needs real-client evidence.
//   fast:    everything else (port content, scenarios, docs); required checks decide.
// Paths, not labels, choose the lane: a label can show it but never lower it.
//   node .github/scripts/merge-lane.mjs <file-with-one-path-per-line>
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const CAUTION = [
  [/^engine\//, "engine, host or engine pin"],
  [/^api\//, "mod ABI and SDK"],
  [/^(host|agent|packer)\//, "server host, deploy agent or packer"],
  [/^companion\//, "client companion protocol"],
  [/^packs\//, "pack manifest or lock"],
  [/^(client-testkit|reference-client-testkit)\//, "test oracle"],
  [/^\.github\//, "CI, rules or repository policy"],
  [/^scripts\/(repo-rules|agent-context-budget|perf-gate|perf|check|shared-server|preflight)\.(mjs|ps1)$/, "merge gate or build identity"],
  [/^(Cargo\.toml|rust-toolchain\.toml)$/, "workspace or toolchain"],
  [/^(AGENTS|CLAUDE|CONTRIBUTING)\.md$|^\.agents\//, "agent instructions"],
];
const VISUAL = [
  [/^tests\/client\//, "real-client test"],
  [/^mods\/[^/]+\/resources\/assets\//, "client assets"],
];

export function classify(paths) {
  const reasons = { caution: new Map(), visual: new Map() };
  for (const path of paths) {
    for (const [lane, rules] of [["caution", CAUTION], ["visual", VISUAL]]) {
      const hit = rules.find(([pattern]) => pattern.test(path));
      if (hit) {
        if (!reasons[lane].has(hit[1])) reasons[lane].set(hit[1], path);
        break;
      }
    }
  }
  const lane = reasons.caution.size ? "caution" : reasons.visual.size ? "visual" : "fast";
  const why = [...(lane === "fast" ? [] : reasons[lane])].map(([reason, path]) => `${reason} (${path})`);
  return { lane, why };
}

// The verdict for the required check. Only caution blocks, and only until the current head is reviewed.
// `outside`: the author has no write access. Every lane then needs a review of the current head,
// enforced whatever MERGE_LANE_ENFORCE says.
export function decide(lane, labels, enforce, outside = false) {
  if (labels.includes("reviewed")) return { ok: true, note: "" };
  if (outside) {
    return { ok: false, note: "outside contributor: a maintainer reviews this head and adds the `reviewed` label" };
  }
  if (lane !== "caution") return { ok: true, note: "" };
  const note = "caution lane: the coordinator reviews this head and adds the `reviewed` label";
  return { ok: !enforce, note: enforce ? note : `${note} (dry run, not enforced yet)` };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const paths = readFileSync(process.argv[2], "utf8").split("\n").map((p) => p.trim()).filter(Boolean);
  const { lane, why } = classify(paths);
  process.stdout.write(`${JSON.stringify({ lane, why })}\n`);
}
