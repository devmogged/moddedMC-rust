import assert from "node:assert/strict";
import test from "node:test";
import { countTestDelta, render, MARKER } from "./test-delta.mjs";

const file = (filename, status, patch = "", extras = {}) => ({
  filename, status, patch,
  additions: patch.split("\n").filter(line => line.startsWith("+")).length,
  deletions: patch.split("\n").filter(line => line.startsWith("-")).length,
  ...extras,
});

test("counts Rust attributes but not context, comments or unrelated attributes", () => {
  const delta = countTestDelta([file("mods/foo/src/lib.rs", "modified", [
    "@@ -1,4 +1,7 @@",
    " #[test]",
    "-#[test]",
    "+    #[tokio::test(flavor = \"multi_thread\")]",
    "+#[rstest]",
    "+#[test]",
    "+#[test_case(1)]",
    "+// #[test]",
    "+#[contest]",
  ].join("\n"))]);
  assert.deepEqual(delta.kinds.Rust, { added: 3, removed: 1 });
  assert.equal(delta.net, 2);
  assert.equal(delta.incomplete, false);
});

test("counts Python declarations only in test files", () => {
  const patch = "@@ -1 +1,2 @@\n-    def test_old(self):\n+    def test_new(self):\n+async def test_async():";
  const delta = countTestDelta([
    file("scripts/test-assets.py", "modified", patch),
    file("tests/unit/example.py", "modified", patch),
    file("mods/foo/generate.py", "modified", patch),
    file("mods/foo/test_generate.py", "modified", patch),
    file("mods/foo/generate_test.py", "modified", patch),
  ]);
  assert.deepEqual(delta.kinds.Python, { added: 8, removed: 4 });
});

test("counts only scenario file additions, removals and moves between kinds", () => {
  const delta = countTestDelta([
    file("tests/scenarios/new.txt", "added"),
    file("tests/scenarios/old.txt", "removed"),
    file("tests/scenarios/changed.txt", "modified"),
    file("tests/scenarios/renamed.txt", "renamed", "", { previous_filename: "tests/scenarios/previous.txt" }),
    file("tests/oracle/moved.txt", "renamed", "", { previous_filename: "tests/scenarios/moved.txt" }),
    file("tests/oracle/copied.txt", "copied", "", { previous_filename: "tests/oracle/original.txt" }),
    file("tests/scenarios/fixtures/config.json", "added"),
  ]);
  assert.deepEqual(delta.kinds.Scenarios, { added: 1, removed: 2 });
  assert.deepEqual(delta.kinds.Oracle, { added: 2, removed: 0 });
  assert.equal(delta.net, 1);
});

test("flags omitted and truncated API data without inventing counts", () => {
  for (const delta of [
    countTestDelta([file("src/lib.rs", "removed", "", { deletions: 10 })]),
    countTestDelta([file("src/lib.rs", "modified", "@@ -1 +1 @@\n+#[test]", { additions: 2 })]),
    countTestDelta([], 3001),
    countTestDelta([file("src/lib.txt", "renamed", "", { previous_filename: "src/lib.rs" })]),
  ]) {
    assert.equal(delta.incomplete, true);
    assert.match(render(delta), /Partial count/);
  }
});

test("warns about net removals; retains existing comments when the delta returns to zero", () => {
  const removed = countTestDelta([file("src/lib.rs", "removed", "@@ -1 +0,0 @@\n-#[test]")]);
  assert.match(render(removed), /WARNING: More tests removed than added/);
  const empty = countTestDelta([]);
  assert.equal(render(empty), null);
  assert.ok(render(empty, true).startsWith(MARKER));
  assert.doesNotMatch(render(empty, true), /WARNING/);
  const replacement = countTestDelta([file("src/lib.rs", "modified", "@@ -1 +1 @@\n-#[test]\n+#[rstest]")]);
  assert.match(render(replacement), /\| Rust \| 1 \| 1 \| 0 \|/);
});
