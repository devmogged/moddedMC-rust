import assert from "node:assert/strict";
import { test } from "node:test";
import { lintTrackedPaths, lintWorkflow } from "./check-workflows.mjs";

const checkout = "actions/checkout@" + "a".repeat(40);
const step = (action = checkout, ref = "") => [
  "      - uses: " + action + " # v4.2.2",
  "        with:",
  "          persist-credentials: false",
  ...(ref ? ["          ref: " + ref] : []),
].join("\n");
const workflow = (steps = step(), event = "pull_request") => [
  "name: Example",
  "# Explain why this workflow exists.",
  "on: " + event,
  "permissions: { contents: read }",
  "jobs:",
  "  lint:",
  "    runs-on: ubuntu-24.04",
  "    timeout-minutes: 5",
  "    steps:",
  steps,
  "",
].join("\n");
const lint = source => lintWorkflow("fixture.yml", source);
const has = (errors, message) => assert.ok(errors.some(error => error.includes(message)), errors.join("\n"));

test("valid workflow, local action, and script containing YAML-like text", () => {
  assert.deepEqual(lint(workflow(step() + "\n      - uses: ./.github/actions/setup\n      - run: |\n          uses: unpinned\n          head.sha: value")), []);
  assert.deepEqual(lint(workflow(step(checkout, "${{ github.event.pull_request.head.sha }}"))), []);
});

test("permissions, header, timeout, pin and version comment are checked", () => {
  const original = workflow();
  has(lint(original.replace("permissions: { contents: read }\n", "")), "permissions block");
  has(lint(original.replace("contents: read", "contents: write")), "grant contents: write");
  has(lint(original.replace("# Explain why this workflow exists.\n", "")), "header comment");
  has(lint(original.replace("    timeout-minutes: 5\n", "")), "timeout-minutes");
  has(lint(workflow(step("actions/checkout@v4"))), "full commit SHA");
  has(lint(original.replace(" # v4.2.2", "")), "version comment");
  assert.deepEqual(lint(original.replace("# v4.2.2", "# v4.2.2 (upstream tag)")), []);
  has(lint(original.replace("# v4.2.2", "# v4.2.2oops")), "version comment");
  has(lint(original.replace("jobs:", "jobs:\n  broken: [")), "invalid YAML");
});

test("checkout credentials must be disabled or explicitly waived on that step", () => {
  const missing = workflow().replace("          persist-credentials: false", "          fetch-depth: 1");
  has(lint(missing), "persist-credentials: false");
  assert.deepEqual(lint(missing.replace("      - uses:", "      # lint-allow: persist-credentials\n      - uses:")), []);
  const unsafe = workflow(step() + "\n      - uses: " + checkout + " # v4.2.2")
    .replace("          persist-credentials: false", "          persist-credentials: true # lint-allow: persist-credentials");
  assert.equal(lint(unsafe).filter(error => error.includes("persist-credentials: false")).length, 1);
});

test("privileged workflows reject untrusted checkout refs, but may read PR metadata", () => {
  const head = "${{ github.event.pull_request.head.sha }}";
  for (const event of ["pull_request_target", "[push, pull_request_target]", "{ workflow_run: {} }"]) {
    has(lint(workflow(step(checkout, head), event)), "must not check out PR head");
    assert.deepEqual(lint(workflow(step(checkout, "${{ github.event.pull_request.base.sha }}") +
      "\n      - run: echo head.sha", event)), []);
  }
  has(lint(workflow(step(checkout, "${{ github.event.workflow_run.head_sha }}"), "workflow_run")), "must not check out PR head");
  has(lint(workflow(step(checkout, "${{ github.event['pull_request']['head']['ref'] }}"), "pull_request_target")), "must not check out PR head");
});

test("tracked evidence rejected; actual resources and app icons allowed", () => {
  const errors = lintTrackedPaths([
    ".github/pr-assets/notes.txt", "screenshot.PNG", "test/clip.mp4",
    "assets/image.jpg", "docs/example.gif", "mods/example/resources/assets/mod/texture.png",
    "app/app-icon.png", "app/src-tauri/icons/32x32.png", "src/main.rs",
  ]);
  assert.equal(errors.length, 3);
  for (const path of [".github/pr-assets/notes.txt", "screenshot.PNG", "test/clip.mp4"]) has(errors, path);
});
