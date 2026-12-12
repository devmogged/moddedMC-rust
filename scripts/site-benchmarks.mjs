// Run from the repo root after generating the optional CI feed.
import { readFileSync, writeFileSync } from "node:fs";
import { comparisons, escapeText as esc, number, percent, recorded, width } from "../site/benchmarks.mjs";

const [input = "site/perf-latest.json", output = "site/perf-latest.svg", archive = "docs/perf.json"] = process.argv.slice(2);
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
let result;
try {
  result = comparisons(read(input))[0];
} catch (error) {
  console.warn(`Benchmark feed unavailable: ${error.message}`);
}
result ??= recorded(read(archive).benchmarks);

function chart(run) {
  const metrics = run?.metrics ?? [];
  const height = 146 + 42 * metrics.length;
  const title = run ? `${run.name}  /  PR #${run.pr}` : "No recorded comparison available";
  const caption = !run ? "Open the benchmark archive for individual measurements."
    : run.recorded ? `Historical recording  /  ${run.date}  /  No current CI comparison available`
    : `${run.date.slice(0, 16).replace("T", " ")} UTC  /  ${run.base.slice(0, 8)} vs ${run.sha.slice(0, 8)}  /  Tested candidate`;
  const text = (x, y, content, fill = "#fff6e4", anchor = "start", size = 18) =>
    `<text x="${x}" y="${y}" fill="${fill}" text-anchor="${anchor}" font-size="${size}">${esc(content)}</text>`;
  const base = "#c0b5f2", head = "#77e3cb";
  const rows = metrics.map(({ name, unit, base: a, head: b }, i) => {
    const y = 134 + 42 * i;
    return `<g>
      <rect x="20" y="${y - 26}" width="860" height="40" fill="${i % 2 ? "#242646" : "#202241"}"/>
      ${text(34, y, name)}${text(226, y, unit, "#b9bddb", "end", 15)}
      <rect x="249" y="${y - 16}" width="${2.05 * width(a, b)}" height="7" fill="${base}"/>
      <rect x="249" y="${y - 5}" width="${2.05 * width(b, a)}" height="7" fill="${head}"/>
      ${text(591, y, number(a), base, "end")}${text(737, y, number(b), head, "end")}
      ${text(855, y, percent(b, a), "#fff6e4", "end")}
    </g>`;
  }).join("\n");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="900" height="${height}" viewBox="0 0 900 ${height}" font-family="Segoe UI, Arial, sans-serif" font-weight="600" role="img" aria-labelledby="title note">
    <title id="title">${esc(title)}</title>
    <desc id="note">${esc(caption)}. Bars share a scale within each row.</desc>
    <rect width="900" height="${height}" fill="#181a38" rx="12"/>
    ${text(34, 39, title, "#ffb168", "start", 25)}
    ${text(34, 66, caption, "#d1d2eb")}
    ${run ? text(34, 96, "Metric", "#b9bddb") + text(249, 96, "Scale per row", "#b9bddb", "start", 16)
      + text(591, 96, "Base", base, "end") + text(737, 96, "Candidate", head, "end")
      + text(855, 96, "Change", "#b9bddb", "end") : ""}
    ${rows}
</svg>\n`;
}

writeFileSync(output, chart(result));
