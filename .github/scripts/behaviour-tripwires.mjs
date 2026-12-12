// Flags diff lines where a change can make the game do less while looking faster: per-tick work
// moved to every Nth tick, changed constants, removed output, removed probes, ignored tests.
// A hit is not a verdict. The reviewer clears each one against the original mod or vanilla.
// CLI for repos without the workflow: node behaviour-tripwires.mjs <owner/repo> <pr>
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const CADENCE = /%\s*\d+\s*[!=]=\s*0|\.is_multiple_of\(\s*\w+\s*\)/;
const RULES = [
  { side: "+", rust: true, re: CADENCE, rule: "work now runs only every Nth tick", unlessRemoved: true },
  { side: "-", rust: true, re: /\b(send_packet|send_component|broadcast\w*|play_sound\w*|spawn_particle\w*|publish_\w+)\(/, rule: "removed a packet, sound, particle or publish call" },
  { side: "+", rust: true, re: /#\[ignore\b/, rule: "test ignored" },
  { side: "-", path: /^tests\/bench\/.*\.txt$/, re: /^\s*probe\s/, rule: "game-state probe removed" },
];
const CONSTANT = /^\s*(?:pub(?:\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:[^=]+=\s*([^;]+);/;

export function findTripwires(files) {
  const hits = [];
  for (const file of files) {
    const rust = file.filename.endsWith(".rs");
    const removedConstants = new Map();
    const addedConstants = [];
    // A cadence the file already had (an edited or moved line) is not a new throttle.
    const removedCadences = new Set((file.patch ?? "").split("\n")
      .filter(line => line.startsWith("-") && !line.startsWith("---"))
      .map(line => CADENCE.exec(line)?.[0].replace(/\s+/g, ""))
      .filter(Boolean));
    for (const line of (file.patch ?? "").split("\n")) {
      const side = line[0];
      if ((side !== "+" && side !== "-") || line.startsWith("+++") || line.startsWith("---")) continue;
      const text = line.slice(1);
      if (rust && /^\s*\/\//.test(text)) continue;
      for (const r of RULES) {
        const match = r.side === side && (!r.rust || rust) && (!r.path || r.path.test(file.filename)) && r.re.exec(text);
        if (match && !(r.unlessRemoved && removedCadences.has(match[0].replace(/\s+/g, "")))) {
          hits.push({ file: file.filename, rule: r.rule, line: text.trim() });
        }
      }
      const constant = rust && CONSTANT.exec(text);
      if (constant) (side === "-" ? removedConstants.set(constant[1], constant[2].trim()) : addedConstants.push(constant));
    }
    for (const [, name, value] of addedConstants) {
      const before = removedConstants.get(name);
      if (before !== undefined && before !== value.trim()) {
        hits.push({ file: file.filename, rule: `constant ${name} changed from ${before}`, line: `${name} = ${value.trim()}` });
      }
    }
  }
  return hits;
}

export function renderTripwires(hits, limit = 40) {
  if (hits.length === 0) return [];
  const cell = s => s.replace(/\|/g, "\\|").slice(0, 120);
  const lines = [
    "", "### Behaviour tripwires", "",
    "Each line below can make the game do less while looking faster. The reviewer clears it against the original mod or vanilla before merging.", "",
    "| File | Why | Line |", "| --- | --- | --- |",
    ...hits.slice(0, limit).map(h => `| \`${h.file}\` | ${h.rule} | \`${cell(h.line)}\` |`),
  ];
  if (hits.length > limit) lines.push("", `${hits.length - limit} more not shown.`);
  return lines;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [repo, pr] = process.argv.slice(2);
  if (!repo || !pr) {
    console.error("usage: behaviour-tripwires.mjs <owner/repo> <pr>");
    process.exit(2);
  }
  const files = JSON.parse(execFileSync("gh", ["api", "--paginate", "--slurp", `repos/${repo}/pulls/${pr}/files?per_page=100`], { encoding: "utf8", maxBuffer: 256 << 20 })).flat();
  const hits = findTripwires(files);
  console.log(hits.length ? renderTripwires(hits, 200).join("\n") : "No behaviour tripwires.");
}
