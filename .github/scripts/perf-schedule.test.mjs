import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

// Exercise the actual github-script steps against offline responses, including
// the job and step names GitHub returns on a later run attempt.
function workflow(name) {
  const source = readFileSync(new URL(`../workflows/${name}.yml`, import.meta.url));
  return JSON.parse(execFileSync("python", ["-c",
    "import json,sys,yaml; print(json.dumps(yaml.load(sys.stdin, Loader=yaml.BaseLoader)))",
  ], { input: source }));
}
const suite = workflow("perf-suite");
const retry = workflow("perf-resume");
const repo = { owner: "example", repo: "server" };
function execute(step, rest, core = {}) {
  return runInNewContext(`(async () => { ${step.with.script} })()`, {
    context: { repo }, github: { rest }, core: { setFailed: assert.fail, ...core },
    setTimeout: (callback) => callback(),
  });
}

test("only the daily timer and manual requests can create a suite", () => {
  assert.deepEqual(Object.keys(suite.on).sort(), ["schedule", "workflow_dispatch"]);
  assert.deepEqual(suite.on.schedule, [{ cron: "30 9 * * *" }]);
  assert.deepEqual(retry.on.workflow_run, { workflows: ["CI"], branches: ["main"], types: ["completed"] });
  const checkout = suite.jobs.suite.steps.find(step => step.uses?.startsWith("actions/checkout@"));
  assert.equal(checkout.with.ref, "${{ needs.main.outputs.commit }}");
  assert.equal(checkout.with.ref, suite.jobs.suite.env.MEASURED_SHA);
  assert.deepEqual(suite.jobs.blacksmith.steps, suite.jobs.suite.steps);
  assert.equal(suite.jobs.suite["continue-on-error"], undefined);
});

test("fall back only before admission and refuse to publish failed benchmarks", () => {
  const { blacksmith, suite: fallback, publish } = suite.jobs;
  assert.equal(blacksmith.steps[0].id, "started");
  assert.equal(blacksmith.steps.at(-1).id, "completed");
  assert.equal(blacksmith.steps.at(-1).if, "success()");
  const main = { result: "success", outputs: { commit: "passed" } };
  for (const [started, completed, githubResult, useFallback, fail] of [
    ["", "", "success", true, false],
    ["", "", "failure", true, true],
    ["true", "", "skipped", false, true],
    ["true", "true", "skipped", false, false],
  ]) {
    const needs = { main, blacksmith: { outputs: { started, completed } }, suite: { result: githubResult } };
    const context = { needs, github: { ref: "refs/heads/main" }, cancelled: () => false };
    assert.equal(runInNewContext(fallback.if, context), useFallback);
    assert.equal(runInNewContext(publish.if, context), true);
    assert.equal(runInNewContext(publish.steps[0].if, context), fail);
    for (const condition of [fallback.if, publish.if]) {
      assert.equal(runInNewContext(condition, { ...context, cancelled: () => true }), false);
      assert.equal(runInNewContext(condition, { ...context, needs: {
        ...needs, main: { result: "success", outputs: { commit: "" } },
      } }), false);
    }
  }
});

test("a pending, red, missing or superseded main never releases a benchmark", async () => {
  const green = { status: "completed", conclusion: "success", head_sha: "tip" };
  for (const [ci, current, expected] of [
    [green, "tip", "tip"], [green, "new"], [undefined, "tip"],
    [{ ...green, status: "in_progress", conclusion: null }, "tip"],
    [{ ...green, conclusion: "failure" }, "tip"], [{ ...green, head_sha: "old" }, "tip"],
  ]) {
    let pinned;
    const tips = ["tip", current];
    const git = { getRef: () => ({ data: { object: { sha: tips.shift() } } }) };
    const actions = { listWorkflowRuns: (query) => {
      assert.equal(query.event, "push");
      assert.equal(query.branch, "main");
      assert.equal(query.head_sha, "tip");
      return { data: { workflow_runs: ci ? [ci] : [] } };
    } };
    await execute(suite.jobs.main.steps[0], { git, actions }, {
      setOutput: (key, value) => { assert.equal(key, "commit"); pinned = value; },
    });
    assert.equal(pinned, expected);
  }
});

test("CI resumes only an explicitly deferred request, never a finished benchmark", async () => {
  const main = suite.jobs.main;
  const deferred = { name: main.name, status: "completed", conclusion: "success",
    steps: [{ name: main.steps.at(-1).name, conclusion: "success" }] };
  for (const [gate, event, conclusion, attempt, count] of [
    [deferred, "schedule", "success", 1, 1],
    [deferred, "workflow_dispatch", "success", 1, 1],
    [deferred, "push", "success", 1, 0],
    [deferred, "schedule", "cancelled", 1, 0],
    [deferred, "schedule", "success", 2, 0],
    [{ ...deferred, conclusion: "failure" }, "schedule", "failure", 1, 0],
    [{ ...deferred, steps: [{ name: deferred.steps[0].name, conclusion: "skipped" }] }, "schedule", "success", 1, 0],
    [null, "schedule", "success", 1, 0],
  ]) {
    const reruns = [];
    const actions = {
      listWorkflowRuns: () => ({ data: { workflow_runs: [{ event, id: 12, run_attempt: 1 }] } }),
      listJobsForWorkflowRun: ({ filter }) => {
        assert.equal(filter, "latest");
        return { data: { jobs: gate ? [gate] : [] } };
      },
      getWorkflowRun: () => ({ data: { status: "completed", conclusion, run_attempt: attempt } }),
      reRunWorkflow: ({ run_id }) => reruns.push(run_id),
    };
    await execute(retry.jobs.resume.steps[0], { actions });
    assert.deepEqual(reruns, count ? [12] : []);
  }
});
