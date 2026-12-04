import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

// Exercise the actual inline github-script, with no GitHub writes.
const workflow = readFileSync(new URL("../workflows/pr-labels.yml", import.meta.url), "utf8");
const script = workflow.split("          script: |")[1];
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const run = new AsyncFunction("github", "context", "core", script);

const file = (filename, additions, deletions = 0) => ({ filename, additions, deletions });

async function label(files, { head = "current", labels = [], state = "open" } = {}) {
  const writes = [];
  const github = {
    paginate: async (method, args) => {
      assert.equal(method, github.rest.pulls.listFiles);
      assert.equal(args.per_page, 100);
      return files;
    },
    rest: {
      pulls: {
        listFiles() {},
        get: async () => ({
          data: { state, head: { sha: head }, labels: labels.map((name) => ({ name })) },
        }),
      },
      issues: {
        removeLabel: async ({ name }) => writes.push(["remove", name]),
        addLabels: async ({ labels }) => writes.push(["add", ...labels]),
      },
    },
  };
  await run(github, {
    repo: { owner: "owner", repo: "repo" },
    payload: { pull_request: { number: 1, head: { sha: "current" }, labels: [] } },
  }, { info() {} });
  return writes;
}

const testFiles = [
  "tests/fixtures/data.json", "mods/foo/tests/scenario.txt", "src/thing_test.rs",
  "src/thing_tests.rs", "src/tests.rs", ".github/scripts/pr-size.test.mjs",
  "scripts/test-example.py",
];
const lockFiles = ["Cargo.lock", "engine/Cargo.lock", "foo.lock", "package-lock.json", "pnpm-lock.yaml"];

test("mixed PR excludes all recognized test and lock files", async () => {
  for (const path of [...testFiles, ...lockFiles]) {
    assert.deepEqual(await label([file("src/lib.rs", 8, 1), file(path, 2000)]), [["add", "size:XS"]], path);
  }
});

test("test-only PR counts every test file, but no locks", async () => {
  for (const path of testFiles) {
    assert.deepEqual(await label([file(path, 24, 6), file("Cargo.lock", 2000)]), [["add", "size:M"]], path);
  }
  assert.deepEqual(await label(lockFiles.map((path) => file(path, 2000))), [["add", "size:XS"]]);
});

test("threshold boundaries and deletions are preserved", async () => {
  for (const [lines, size] of [[0, "XS"], [9, "XS"], [10, "S"], [29, "S"], [30, "M"],
    [99, "M"], [100, "L"], [499, "L"], [500, "XL"], [999, "XL"], [1000, "XXL"]]) {
    assert.deepEqual(await label([file("src/lib.rs", 0, lines)]), [["add", `size:${size}`]]);
  }
});

test("uses live labels and leaves unrelated labels alone", async () => {
  assert.deepEqual(await label([file("src/lib.rs", 10)], { labels: ["size:XL", "area:api"] }),
    [["remove", "size:XL"], ["add", "size:S"]]);
  assert.deepEqual(await label([file("src/lib.rs", 10)], { labels: ["size:S"] }), []);
});

test("superseded and closed PRs do not write size labels", async () => {
  assert.deepEqual(await label([file("src/lib.rs", 10)], { head: "new" }), []);
  assert.deepEqual(await label([file("src/lib.rs", 10)], { state: "closed" }), []);
});
