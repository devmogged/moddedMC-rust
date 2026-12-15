// Render the same no-mod comparison as Pages, even if the optional CI feed is offline.
import { readFileSync, writeFileSync } from "node:fs";
import { escapeText as esc } from "../site/benchmarks.mjs";
import { display, hasComparison, rowsFor, suites } from "../site/comparison.mjs";

const [input = "site/perf-history.json", output = "site/perf-latest.svg", archive = "docs/perf.json"] = process.argv.slice(2);
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
let feed;
try {
  feed = read(input);
} catch (error) {
  console.warn(`Benchmark feed unavailable: ${error.message}`);
}
const run = suites(feed, read(archive).suites).find(hasComparison);
const colors = ["#ffb168", "#77e3cb", "#c0b5f2"];
const headers = ["Java", "Latest tested main", "10 perf merges ago"];
const right = [436, 636, 876];
const text = (x, y, content, fill = "#fff6e4", anchor = "start", size = 17) =>
  `<text x="${x}" y="${y}" fill="${fill}" text-anchor="${anchor}" font-size="${size}">${esc(content)}</text>`;
const title = "Server performance · no mods";
const caption = run
  ? `${run.date.slice(0, 16).replace("T", " ")} UTC · ${run.runner.cpu} · ${run.runner.cores} threads`
  : "No three-way run is available. Open the performance page for recorded tests.";
let y = 88;
const body = [text(24, 36, title, "#fff6e4", "start", 24), text(24, 64, caption, "#c7c9e3", "start", 15)];
if (run) {
  const refs = [run.java_version, run.commit.slice(0, 8), run.reference.commit.slice(0, 8)];
  body.push(text(24, y + 23, "Workload"));
  for (const [i, header] of headers.entries()) {
    body.push(text(right[i], y + 15, header, colors[i], "end", 18),
      text(right[i], y + 37, refs[i], "#c7c9e3", "end", 15));
  }
  y += 54;
  let group;
  for (const row of rowsFor(run, "none")) {
    if (row.group !== group) {
      group = row.group;
      body.push(`<rect x="0" y="${y}" width="900" height="32" fill="#31355d"/>`,
        text(24, y + 22, group, "#fff6e4", "start", 15));
      y += 32;
    }
    body.push(text(24, y + 27, row.label));
    const max = Math.max(...row.values.filter(Number.isFinite));
    for (const [i, value] of row.values.entries()) {
      body.push(text(right[i], y + 24, display(value, row.key), colors[i], "end"));
      if (max > 0 && Number.isFinite(value)) {
        body.push(`<rect x="${right[i] - 145}" y="${y + 32}" width="145" height="4" fill="#454974"/>`,
          `<rect x="${right[i] - 145}" y="${y + 32}" width="${145 * value / max}" height="4" fill="${colors[i]}"/>`);
      }
    }
    y += 46;
  }
  body.push(text(24, y + 20, "Shorter times are better. Bars compare one row at a time. A dash means no valid reading.", "#c7c9e3", "start", 15));
  y += 35;
}

writeFileSync(output, `<svg xmlns="http://www.w3.org/2000/svg" width="900" height="${y}" viewBox="0 0 900 ${y}"
  font-family="Segoe UI, Arial, sans-serif" font-weight="600" role="img" aria-labelledby="title note">
  <title id="title">${title}</title><desc id="note">${esc(caption)}</desc>
  <rect width="900" height="${y}" fill="#181a38" rx="12"/>
  ${body.join("\n  ")}
</svg>\n`);
