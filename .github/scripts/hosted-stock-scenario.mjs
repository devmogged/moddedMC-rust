// Manual stock-only qualification on one independently approved exact product.
// This trusted-main manifest is intentionally inert until a reviewed change
// supplies the current owned draft's exact head, tree, engine and review.
import { execFileSync } from "node:child_process";
import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";

export const REPOSITORY = "devmogged/moddedMC-rust";
const ENGINE_URL = "https://github.com/devmogged/mmc-engine.git";
const RUNNER = "scripts/scenario.ps1";
const GITMODULES = ".gitmodules";
const MODULE = "engine/pumpkin";
const SHA = /^[0-9a-f]{40}$/;
const WRITER = new Set(["admin", "maintain", "write"]);
const KNOWN_PERMISSION = new Set([...WRITER, "triage", "read", "none"]);
const DECISION = new Set(["APPROVED", "CHANGES_REQUESTED", "DISMISSED"]);
const STOCK_STEPS = new Set(["start", "stop", "cmd", "wait", "await", "await-cmd",
  "await-all", "expect", "expect-all", "reject", "reject-log", "botstart", "bot"]);

// Add profiles only through reviewed main changes. No wildcard suite, paths,
// remote mod archives, reference downloads, or alternate runner for refused work.
export const PROFILES = Object.freeze({
  "end-arena-retention": Object.freeze({
    enabled: false,
    pr: 4853,
    branch: "dot/end-arena-retention-regression",
    scenario: "tests/scenarios/survival-end-restart.txt",
    scenarioBlob: "d30a0a5fb79f3e150d84e3b948038a0e3ead40e8",
    head: null,
    tree: null,
    engine: null,
    reviewId: null,
  }),
});

function require(condition, message) {
  if (!condition) throw new Error(message);
}

function hash(value) {
  return typeof value === "string" && SHA.test(value);
}

export function enabledProfile(name, profiles = PROFILES) {
  require(typeof name === "string" && Object.hasOwn(profiles, name), "unapproved stock suite");
  const profile = profiles[name];
  require(profile.enabled === true, "stock suite is disabled pending exact independent approval");
  require(Number.isInteger(profile.pr) && profile.pr > 0 &&
    /^dot\/[a-z0-9-]+$/.test(profile.branch) &&
    profile.scenario === "tests/scenarios/survival-end-restart.txt" &&
    hash(profile.scenarioBlob) && hash(profile.head) && hash(profile.tree) &&
    hash(profile.engine) && Number.isInteger(profile.reviewId) && profile.reviewId > 0,
  "invalid approved stock profile");
  return profile;
}

function sameLogin(left, right) {
  return typeof left === "string" && left.length > 0 &&
    typeof right === "string" && right.length > 0 &&
    left.toLowerCase() === right.toLowerCase();
}

function standingObjectors(pr, reviews) {
  const latest = new Map();
  for (const item of reviews) {
    const login = item.user?.login;
    if (typeof login !== "string" || sameLogin(login, pr.user?.login) || !DECISION.has(item.state)) continue;
    latest.set(login.toLowerCase(), item);
  }
  return [...latest.values()].filter((item) => item.state === "CHANGES_REQUESTED")
    .map((item) => item.user.login);
}

export function authorize(profile, { event, repository, ref, attempt, actor, sender,
  actorPermission, authorPermission, reviewerPermission, objectorPermissions, pr, reviews }) {
  require(profile.enabled === true && event === "workflow_dispatch" && repository === REPOSITORY &&
    ref === "refs/heads/main" && attempt === "1", "not a first manual dispatch on canonical main");
  require(sameLogin(actor, sender) && WRITER.has(actorPermission), "dispatcher is not a writer");
  require(pr.number === profile.pr && pr.state === "open" && pr.draft === true &&
    pr.head?.repo?.full_name === REPOSITORY && pr.base?.repo?.full_name === REPOSITORY &&
    pr.base.ref === "main" && pr.head.ref === profile.branch && pr.head.sha === profile.head,
  "approved owned draft or head changed");
  require(typeof pr.user?.login === "string" && pr.user.login.length > 0 &&
    WRITER.has(authorPermission), "draft author is not a writer");
  const review = reviews.find((item) => item.id === profile.reviewId);
  require(review?.state === "APPROVED" && review.commit_id === profile.head &&
    typeof review.user?.login === "string" && !sameLogin(review.user.login, pr.user?.login) &&
    WRITER.has(reviewerPermission), "independent exact review missing, revoked or unauthorized");
  const latest = reviews.filter((item) => sameLogin(item.user?.login, review.user.login) &&
    DECISION.has(item.state)).at(-1);
  require(latest?.id === review.id, "independent reviewer changed their decision");
  for (const login of standingObjectors(pr, reviews)) {
    const key = login.toLowerCase();
    require(objectorPermissions && Object.hasOwn(objectorPermissions, key) &&
      KNOWN_PERMISSION.has(objectorPermissions[key]), "unverified standing review objection");
    require(!WRITER.has(objectorPermissions[key]), "standing maintainer objection prevents hosted proof");
  }
}

export async function admitFromGitHub(github, context, suite, attempt) {
  const profile = enabledProfile(suite);
  const repo = context.repo;
  require(context.eventName === "workflow_dispatch" && context.ref === "refs/heads/main" &&
    `${repo.owner}/${repo.repo}` === REPOSITORY && attempt === "1",
  "not a first manual dispatch on canonical main");
  const { data: pr } = await github.rest.pulls.get({ ...repo, pull_number: profile.pr });
  const reviews = await github.paginate(github.rest.pulls.listReviews,
    { ...repo, pull_number: profile.pr, per_page: 100 });
  const review = reviews.find((item) => item.id === profile.reviewId);
  require(typeof pr.user?.login === "string" && typeof review?.user?.login === "string",
    "approved owner/reviewer unavailable");
  async function permission(username) {
    const { data } = await github.rest.repos.getCollaboratorPermissionLevel({ ...repo, username });
    return data.permission;
  }
  authorize(profile, {
    event: context.eventName, repository: `${repo.owner}/${repo.repo}`,
    ref: context.ref, attempt, actor: context.actor, sender: context.payload.sender?.login,
    actorPermission: await permission(context.actor), authorPermission: await permission(pr.user.login),
    reviewerPermission: await permission(review.user.login),
    objectorPermissions: Object.fromEntries(await Promise.all(
      standingObjectors(pr, reviews).map(async (login) => [login.toLowerCase(), await permission(login)]))),
    pr, reviews,
  });
  return profile;
}

function git(root, ...args) {
  return execFileSync("git", ["-C", root, ...args], { encoding: "utf8" }).trim();
}

function treeEntry(root, name) {
  const line = git(root, "ls-tree", "HEAD", "--", name);
  const match = /^(100644|160000) (blob|commit) ([0-9a-f]{40})\t(.+)$/.exec(line);
  require(match && match[4] === name, "missing or unexpected tree entry: " + name);
  return { mode: match[1], type: match[2], sha: match[3] };
}

function regularPath(root, name, directory = false) {
  const parts = name.split("/");
  require(parts.every((part) => /^[a-zA-Z0-9._-]+$/.test(part) && part !== "." && part !== ".."),
    "invalid relative path");
  const base = resolve(root);
  require(realpathSync(base) === base, "linked checkout root");
  let path = base;
  for (const [index, part] of parts.entries()) {
    path = join(path, part);
    const entry = lstatSync(path);
    require(!entry.isSymbolicLink() &&
      (index < parts.length - 1 || directory ? entry.isDirectory() : entry.isFile()),
    "linked or nonregular input: " + name);
  }
  return path;
}

function regularBlob(root, name) {
  const path = regularPath(root, name);
  const entry = treeEntry(root, name);
  require(entry.mode === "100644" && entry.type === "blob" &&
    git(root, "hash-object", "--no-filters", "--", path) === entry.sha,
  "checkout bytes differ from the committed file: " + name);
  return entry.sha;
}

export function validateStockScenario(source) {
  require(typeof source === "string" && source.length > 0 && source.length <= 65536,
    "invalid stock scenario size");
  for (const raw of source.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.length === 0 || line.startsWith("#")) continue;
    require(STOCK_STEPS.has(line.split(/\s+/, 1)[0]), "non-stock or path-bearing scenario directive");
    require(!/[\u0000-\u0008\u000b-\u001f\u007f]/.test(line), "invalid scenario characters");
  }
}

export function verifyCandidate(profile, trusted, candidate, trustedSha) {
  require(hash(trustedSha) && git(trusted, "rev-parse", "HEAD") === trustedSha,
    "trusted main checkout changed");
  require(git(candidate, "rev-parse", "HEAD") === profile.head &&
    git(candidate, "rev-parse", "HEAD^{tree}") === profile.tree,
  "candidate commit or tree does not match independent approval");
  require(regularBlob(candidate, RUNNER) === regularBlob(trusted, RUNNER),
    "candidate scenario runner differs from trusted main");
  require(regularBlob(candidate, GITMODULES) === regularBlob(trusted, GITMODULES),
    "candidate submodule configuration differs from trusted main");
  const approvedModules = '[submodule "engine/pumpkin"]\n\tpath = engine/pumpkin\n' +
    '\turl = ' + ENGINE_URL + '\n\tignore = dirty\n\tbranch = moddedmc\n';
  require(readFileSync(regularPath(trusted, GITMODULES), "utf8") === approvedModules,
    "trusted main has an unexpected submodule configuration");
  const engine = treeEntry(candidate, MODULE);
  require(engine.mode === "160000" && engine.type === "commit" && engine.sha === profile.engine,
    "candidate engine gitlink differs from approval");
  require(regularBlob(candidate, profile.scenario) === profile.scenarioBlob,
    "stock scenario bytes differ from the fixed allowlist");
  validateStockScenario(readFileSync(regularPath(candidate, profile.scenario), "utf8"));
}

export function verifyEngine(profile, candidate) {
  const path = regularPath(candidate, MODULE, true);
  require(git(path, "rev-parse", "HEAD") === profile.engine &&
    git(path, "remote", "get-url", "origin") === ENGINE_URL,
  "engine checkout or repository differs from approval");
}
