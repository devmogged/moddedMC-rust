import assert from "node:assert/strict";
import test from "node:test";
import { conflictAction, overLimit, parseExemptions, readWithRetry, run } from "./pr-limits.mjs";

const now = Date.parse("2026-12-04T00:00:00Z");
const old = "2026-11-25T00:00:00Z";
const exemptions = parseExemptions("# maintainers\nMaintainer\n");
const pr = (number, changes = {}) => ({ number, state: "open", user: { login: "author", type: "User" },
  head: { sha: `head${number}` }, base: { ref: "main" }, labels: [], mergeable: false,
  updated_at: old, ...changes });
const rebasing = [{ name: "needs-rebase" }];

test("only known conflicts with an expired labeled window close; resolved conflicts clear the label", () => {
  assert.equal(conflictAction(pr(1), exemptions, now), "label");
  assert.equal(conflictAction(pr(1, { labels: rebasing }), exemptions, now), "close-conflict");
  assert.equal(conflictAction(pr(1, { labels: rebasing, updated_at: new Date(now).toISOString() }), exemptions, now), null);
  assert.equal(conflictAction(pr(1, { labels: rebasing, mergeable: null }), exemptions, now), null);
  assert.equal(conflictAction(pr(1, { labels: rebasing, mergeable: true }), exemptions, now), "unlabel");
  assert.equal(conflictAction(pr(1, { user: { login: "MAINTAINER" } }), exemptions, now), null);
  assert.throws(() => parseExemptions("# empty"));
  assert.throws(() => parseExemptions("bad entry"));
});

test("opening PRs cannot close each other; reopening counts all other open PRs", () => {
  const open = [1, 2, 3, 4].map(n => pr(n));
  assert.equal(overLimit(open[2], open, exemptions), false);
  assert.equal(overLimit(open[3], open, exemptions), true);
  assert.equal(overLimit(open[0], open, exemptions, true), true);
  assert.equal(overLimit(pr(4, { user: { login: "author", type: "Bot" } }), open, exemptions), false);
});

function mock({ open = [pr(1, { labels: rebasing })], reads = [], exemptionReads = [], lists = [], event, dryRun = false } = {}) {
  const writes = [], logs = [], delays = [], refs = [];
  const state = new Map(open.map(p => [p.number, p]));
  const github = { paginate: async () => lists.shift() ?? [...state.values()].filter(p => p.state === "open"), rest: {
    pulls: { list() {}, get: async ({ pull_number }) => ({ data: reads.shift() ?? state.get(pull_number) }),
      update: async ({ pull_number }) => { writes.push(["close", pull_number]); state.set(pull_number, { ...state.get(pull_number), state: "closed" }); } },
    issues: { addLabels: async ({ issue_number }) => writes.push(["label", issue_number]),
      removeLabel: async ({ issue_number }) => writes.push(["unlabel", issue_number]),
      createComment: async ({ issue_number }) => writes.push(["comment", issue_number]) },
    repos: { getContent: async ({ ref }) => { refs.push(ref); return { data: { type: "file", encoding: "base64",
      content: Buffer.from(exemptionReads.shift() ?? "maintainer").toString("base64") } }; } },
  } };
  const context = { repo: { owner: "owner", repo: "repo" }, eventName: event ? "pull_request_target" : "schedule",
    payload: { repository: { default_branch: "main" }, action: "opened", pull_request: event } };
  return { writes, logs, delays, refs, execute: () => run({ github, context, core: { info: s => logs.push(s) },
    dryRun, now, sleep: async ms => delays.push(ms) }) };
}

test("a head push, resolved conflict, fresh activity, closure or new exemption prevents stale writes", async () => {
  const snapshot = pr(1, { labels: rebasing });
  for (const change of [{ head: { sha: "new" } }, { mergeable: true }, { updated_at: new Date(now).toISOString() }, { state: "closed" }]) {
    const m = mock({ open: [snapshot], reads: [snapshot, { ...snapshot, ...change }] });
    await m.execute();
    assert.deepEqual(m.writes, []);
    assert.ok(m.logs.some(line => line.includes("policy changed")));
  }
  const m = mock({ open: [snapshot], exemptionReads: ["maintainer", "maintainer\nauthor"] });
  await m.execute();
  assert.deepEqual(m.writes, []);
  assert.deepEqual(m.refs, ["main", "main"]);
});

test("unknown mergeability retries, then safely skips; resolved label is removed", async () => {
  const unknown = pr(1, { labels: rebasing, mergeable: null });
  const m = mock({ open: [unknown] });
  await m.execute();
  assert.deepEqual(m.delays, [1000, 2000]);
  assert.deepEqual(m.writes, []);
  const resolved = mock({ open: [pr(1, { labels: rebasing, mergeable: true })] });
  await resolved.execute();
  assert.deepEqual(resolved.writes, [["unlabel", 1]]);
});

test("open-limit enforcement rechecks the author's count and the event head", async () => {
  const open = [1, 2, 3, 4].map(n => pr(n));
  const countChanged = mock({ open, event: open[3], lists: [open, open.slice(1)] });
  await countChanged.execute();
  assert.deepEqual(countChanged.writes, []);
  const headChanged = mock({ open, event: open[3], reads: [{ ...open[3], head: { sha: "new" } }] });
  await headChanged.execute();
  assert.deepEqual(headChanged.writes, []);
  const live = mock({ open, event: open[3] });
  await live.execute();
  assert.deepEqual(live.writes, [["close", 4], ["comment", 4]]);
});

test("dry run never writes and actual sweep caps writes across a backlog", async () => {
  const dry = mock({ dryRun: true });
  await dry.execute();
  assert.deepEqual(dry.writes, []);
  assert.ok(dry.logs.some(line => line.includes("2 planned writes")));
  const open = Array.from({ length: 80 }, (_, i) => pr(i + 1, { labels: rebasing,
    user: { login: `author${i}`, type: "User" } }));
  const live = mock({ open });
  await live.execute();
  assert.equal(live.writes.length, 50);
  assert.ok(live.logs.some(line => line.includes("budget exhausted")));
});

test("transient reads retry but permission failures do not", async () => {
  let attempts = 0;
  const delays = [];
  assert.equal(await readWithRetry(async () => {
    if (++attempts < 3) throw Object.assign(new Error("temporary"), { status: 502 });
    return "ok";
  }, async ms => delays.push(ms)), "ok");
  assert.deepEqual(delays, [1000, 2000]);
  await assert.rejects(readWithRetry(async () => { throw Object.assign(new Error("forbidden"), { status: 403 }); },
    async () => assert.fail("permission failure must not retry")), /forbidden/);
});
