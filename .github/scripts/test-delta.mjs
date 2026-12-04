// Count declarations and scenario files from GitHub's PR file patches, without running PR code.
export const MARKER = "<!-- test-delta -->";

const declaration = {
  Rust: /^\s*#\[\s*(?:(?:\w+::)*test|(?:\w+::)*rstest)\s*(?:\]|\()/,
  Python: /^\s*(?:async\s+)?def\s+test_\w+\s*\(/,
};

function kindOf(path) {
  if (/^tests\/scenarios\/.*\.txt$/.test(path)) return "Scenarios";
  if (/^tests\/oracle\/.*\.txt$/.test(path)) return "Oracle";
  if (path.endsWith(".rs")) return "Rust";
  if (path.endsWith(".py") && /(?:^|\/)(?:tests\/|test[-_][^/]+\.py$|[^/]+_test\.py$)/.test(path)) return "Python";
  return null;
}

export function countTestDelta(files, expectedFiles = files.length) {
  const kinds = Object.fromEntries(
    ["Rust", "Python", "Scenarios", "Oracle"].map(kind => [kind, { added: 0, removed: 0 }]),
  );
  let incomplete = files.length !== expectedFiles;

  for (const file of files) {
    const before = file.status === "added" || file.status === "copied"
      ? null : kindOf(file.previous_filename ?? file.filename);
    const after = file.status === "removed" ? null : kindOf(file.filename);
    if (before !== after) {
      if (before && !declaration[before]) kinds[before].removed++;
      if (after && !declaration[after]) kinds[after].added++;
    }

    if (!declaration[before] && !declaration[after]) continue;
    // GitHub can omit or truncate patches. A rename across declaration categories
    // can also move unchanged tests that the patch cannot show.
    if ((file.status === "renamed" && before !== after) || file.status === "copied") incomplete = true;
    let additions = 0;
    let deletions = 0;
    let inHunk = false;
    for (const line of (file.patch ?? "").split("\n")) {
      if (line.startsWith("@@ ")) {
        inHunk = true;
        continue;
      }
      if (!inHunk) continue;
      if (line.startsWith("+")) {
        additions++;
        if (declaration[after]?.test(line.slice(1))) kinds[after].added++;
      } else if (line.startsWith("-")) {
        deletions++;
        if (declaration[before]?.test(line.slice(1))) kinds[before].removed++;
      }
    }
    if (additions !== file.additions || deletions !== file.deletions) incomplete = true;
  }

  const totals = Object.values(kinds).reduce(
    (sum, kind) => ({ added: sum.added + kind.added, removed: sum.removed + kind.removed }),
    { added: 0, removed: 0 },
  );
  return { kinds, ...totals, net: totals.added - totals.removed, incomplete };
}

const signed = n => n > 0 ? `+${n}` : String(n);

export function render(delta, hasExisting = false) {
  if (!hasExisting && !delta.added && !delta.removed && !delta.incomplete) return null;
  const lines = [
    MARKER,
    "### Test delta",
    "",
    "| Kind | Added | Removed | Net |",
    "| --- | ---: | ---: | ---: |",
    ...Object.entries(delta.kinds).map(([kind, { added, removed }]) =>
      `| ${kind} | ${added} | ${removed} | ${signed(added - removed)} |`),
    `| **Total** | **${delta.added}** | **${delta.removed}** | **${signed(delta.net)}** |`,
  ];
  if (delta.net < 0) {
    lines.push("", "> **⚠️ WARNING: More tests removed than added.** Review the removals before merging.");
  }
  if (delta.incomplete) {
    lines.push("", "**Partial count:** GitHub omitted files or patch lines, or a rename/copy may hide unchanged declarations. Review the full diff.");
  }
  lines.push("", "Counts test declarations and added/removed scenario and oracle `.txt` files, not executed or parameterized test cases.");
  return lines.join("\n");
}
