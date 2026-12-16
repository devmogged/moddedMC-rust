// Use the same workload, build pair, units and changes as the Performance table.
import { readFileSync, writeFileSync } from "node:fs";
import { change, defaultWorkload, display, escapeText as esc, metricRows, suites, workloads } from "../site/benchmarks.mjs";

const [input = "site/perf-history.json", output = "site/perf-latest.svg", archive = "docs/perf.json"] = process.argv.slice(2);
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
let feed;
try {
  feed = read(input);
} catch (error) {
  console.warn(`Benchmark feed unavailable: ${error.message}`);
}
const choice = defaultWorkload(workloads(suites(feed, read(archive).suites)));
const ink = "#fff6e4", soft = "#c7c9e3", mint = "#77e3cb";
const text = (x, y, value, color = ink, anchor = "start", size = 17) =>
  `<text x="${x}" y="${y}" fill="${color}" text-anchor="${anchor}" font-size="${size}">${esc(value)}</text>`;
const title = choice ? `Server performance · ${choice.set === "none" ? "No mods" : choice.set} · ${choice.label}` : "Server performance";
const run = choice?.run;
const caption = run
  ? `${run.date.slice(0, 16).replace("T", " ")} UTC · ${run.runner.cpu} · ${run.runner.cores} threads`
  : "No three-way run is available. Open the performance page for recorded tests.";
const body = [text(24, 36, title, ink, "start", 24), text(24, 64, caption, soft, "start", 15)];
let y = 82;
if (run) {
  const columns = [
    [24, "Metric", "", ink],
    [375, "Java", `Vanilla ${run.java_version}`, "#ffb168"],
    [550, "Latest main", run.commit.slice(0, 8), mint],
    [761, "10 perf merges ago", run.reference.commit.slice(0, 8), "#c0b5f2"],
    [936, "Change", "vs 10 merges ago", ink],
  ];
  body.push(`<rect y="${y}" width="960" height="59" fill="#12142e"/>`);
  for (const [x, label, sub, color] of columns) {
    body.push(text(x, y + 24, label, color, sub ? "end" : "start"), text(x, y + 44, sub, soft, "end", 14));
  }
  y += 59;
  const summary = new Set(["boot_fresh_s", "boot_restart_s", "join_s", "tick_mean_ms", "tick_p99_ms",
    "tps", "cpu_seconds", "steady_rss_mb", "peak_rss_mb", "wire_kib_per_min_per_player"]);
  for (const row of metricRows(choice).filter((item) => summary.has(item.key))) {
    const diff = change(row);
    body.push(`<rect x="389" y="${y}" width="178" height="42" fill="#28304a"/>`,
      text(24, y + 27, row.label));
    row.values.forEach((v, i) => body.push(text(columns[i + 1][0], y + 27, display(v, row.key), i === 1 ? mint : ink, "end")));
    body.push(text(936, y + 27, diff?.percent ?? diff?.amount ?? "—", ink, "end"),
      `<path d="M24 ${y + 42}H936" stroke="#454974"/>`);
    y += 42;
  }
  body.push(text(24, y + 28, "Change compares the measured main build with main before the last ten merged PRs labelled perf.", soft, "start", 15));
  y += 48;
}

writeFileSync(output, `<svg xmlns="http://www.w3.org/2000/svg" width="960" height="${y}" viewBox="0 0 960 ${y}"
  font-family="Segoe UI, Arial, sans-serif" font-weight="600" role="img" aria-labelledby="title note">
  <title id="title">${esc(title)}</title><desc id="note">${esc(caption)}</desc>
  <rect width="960" height="${y}" fill="#181a38" rx="12"/>
  ${body.join("\n  ")}
</svg>\n`);
