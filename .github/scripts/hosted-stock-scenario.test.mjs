import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { REPOSITORY, authorize, enabledProfile, validateStockScenario, verifyCandidate }
  from "./hosted-stock-scenario.mjs";

const SHA = (letter) => letter.repeat(40);
const PROFILE = {
  enabled: true, pr: 4853, branch: "dot/end-arena-retention-regression",
  scenario: "tests/scenarios/survival-end-restart.txt", scenarioBlob: SHA("a"),
  head: SHA("b"), tree: SHA("c"), engine: SHA("d"), reviewId: 9,
};
const CASES = { "end-arena-retention": PROFILE };

function request() {
  return {
    event: "workflow_dispatch", repository: REPOSITORY, ref: "refs/heads/main", attempt: "1",
    actor: "alice", sender: "alice", actorPermission: "write", authorPermission: "write",
    reviewerPermission: "maintain", objectorPermissions: {},
    pr: {
      number: 4853, state: "open", draft: true, user: { login: "alice" },
      head: { sha: PROFILE.head, ref: PROFILE.branch, repo: { full_name: REPOSITORY } },
      base: { ref: "main", repo: { full_name: REPOSITORY } },
    },
    reviews: [{ id: 9, state: "APPROVED", commit_id: PROFILE.head, user: { login: "reviewer" } }],
  };
}

test("the production allowlist is inert and has no arbitrary path or profile fallback", () => {
  assert.throws(() => enabledProfile("end-arena-retention"), /disabled/);
  for (const name of ["chunky-cancel-expiry", "nullscape-terrain", "../anything", "__proto__"]) {
    assert.throws(() => enabledProfile(name), /unapproved/);
  }
  assert.equal(enabledProfile("end-arena-retention", CASES), PROFILE);
  assert.throws(() => enabledProfile("end-arena-retention", {
    "end-arena-retention": { ...PROFILE, scenario: "tests/scenarios/chunky-cancel-expiry.txt" },
  }), /invalid approved/);
});

test("only first manual owned exact drafts with independent live approval are admitted", () => {
  assert.doesNotThrow(() => authorize(PROFILE, request()));
  for (const mutate of [
    (r) => { r.event = "pull_request_target"; },
    (r) => { r.ref = "refs/heads/other"; },
    (r) => { r.attempt = "2"; },
    (r) => { r.sender = "someone"; },
    (r) => { r.actorPermission = "read"; },
    (r) => { r.authorPermission = "read"; },
    (r) => { r.reviewerPermission = "triage"; },
    (r) => { r.pr.head.repo.full_name = "outside/fork"; },
    (r) => { r.pr.draft = false; },
    (r) => { r.pr.head.sha = SHA("e"); },
    (r) => { r.pr.head.ref = "dot/other"; },
    (r) => { r.reviews[0].commit_id = SHA("e"); },
    (r) => { r.reviews[0].state = "DISMISSED"; },
    (r) => { r.reviews[0].user.login = "ALICE"; },
    (r) => { r.reviews.push({ ...r.reviews[0], id: 10, state: "CHANGES_REQUESTED" }); },
  ]) {
    const input = request();
    mutate(input);
    assert.throws(() => authorize(PROFILE, input));
  }
});

test("another standing writer objection also blocks the named review", () => {
  const input = request();
  input.reviews.push({ id: 10, state: "CHANGES_REQUESTED", commit_id: PROFILE.head,
    user: { login: "second-reviewer" } });
  assert.throws(() => authorize(PROFILE, input), /unverified standing/);
  input.objectorPermissions["second-reviewer"] = "unknown";
  assert.throws(() => authorize(PROFILE, input), /unverified standing/);
  input.objectorPermissions["second-reviewer"] = "write";
  assert.throws(() => authorize(PROFILE, input), /maintainer objection/);
  input.objectorPermissions["second-reviewer"] = "read";
  assert.doesNotThrow(() => authorize(PROFILE, input));
  input.objectorPermissions["second-reviewer"] = "write";
  input.reviews.push({ ...input.reviews[1], id: 11, state: "DISMISSED" });
  assert.doesNotThrow(() => authorize(PROFILE, input));
});

test("the stock directive list rejects any path-bearing mod/reference/config staging", () => {
  assert.doesNotThrow(() => validateStockScenario("# stock\nstart\ncmd tick sprint 240t\nstop\n"));
  for (const line of ["mods target/mods/private.mmc", "datapack /tmp/reference pack",
    "config-file ../setup.json config", "steps extra", "config-update outside x",
    "crash", "recover-crash after-commit", "bot cmd\u0000 x", "shell anything"]) {
    assert.throws(() => validateStockScenario(line));
  }
});

const MODULES = '[submodule "engine/pumpkin"]\n\tpath = engine/pumpkin\n' +
  '\turl = https://github.com/devmogged/mmc-engine.git\n\tignore = dirty\n\tbranch = moddedmc\n';
function git(root, ...args) {
  return execFileSync("git", ["-C", root, ...args], { encoding: "utf8" }).trim();
}

function checkout(root, candidate = false) {
  git(root, "init", "--quiet");
  mkdirSync(join(root, "scripts"), { recursive: true });
  writeFileSync(join(root, "scripts/scenario.ps1"), "# trusted runner\n");
  writeFileSync(join(root, ".gitmodules"), MODULES);
  if (candidate) {
    mkdirSync(join(root, "tests/scenarios"), { recursive: true });
    writeFileSync(join(root, PROFILE.scenario), "start\nstop\n");
  }
  git(root, "add", ".");
  if (candidate) {
    git(root, "update-index", "--add", "--cacheinfo", "160000," + PROFILE.engine + ",engine/pumpkin");
  }
  git(root, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
    "-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "Synthetic checkout");
  return git(root, "rev-parse", "HEAD");
}

test("actual Git tree admission checks the approved head, engine, and unaltered regular blobs", (t) => {
  const root = mkdtempSync(join(tmpdir(), "hosted-proof-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const trusted = join(root, "trusted"), candidate = join(root, "candidate");
  mkdirSync(trusted);
  mkdirSync(candidate);
  const trustedSha = checkout(trusted);
  const head = checkout(candidate, true);
  const profile = {
    ...PROFILE, head, tree: git(candidate, "rev-parse", "HEAD^{tree}"),
    scenarioBlob: git(candidate, "rev-parse", "HEAD:" + PROFILE.scenario),
  };
  assert.doesNotThrow(() => verifyCandidate(profile, trusted, candidate, trustedSha));
  for (const changed of ["head", "tree", "scenarioBlob", "engine"]) {
    assert.throws(() => verifyCandidate({ ...profile, [changed]: SHA("f") }, trusted, candidate, trustedSha));
  }
  const scenario = join(candidate, PROFILE.scenario), source = readFileSync(scenario, "utf8");
  writeFileSync(scenario, "start\nstop\n# changed\n");
  assert.throws(() => verifyCandidate(profile, trusted, candidate, trustedSha), /checkout bytes differ/);
  writeFileSync(scenario, source);
  const runner = join(candidate, "scripts/scenario.ps1"), runnerText = readFileSync(runner, "utf8");
  writeFileSync(runner, "# altered runner\n");
  assert.throws(() => verifyCandidate(profile, trusted, candidate, trustedSha), /checkout bytes differ/);
  writeFileSync(runner, runnerText);
  rmSync(scenario);
  symlinkSync(join(trusted, "scripts/scenario.ps1"), scenario);
  assert.throws(() => verifyCandidate(profile, trusted, candidate, trustedSha), /linked/);
});
