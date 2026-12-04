const DAY = 24 * 60 * 60 * 1000;
const MAX_WRITES = 50;
const MAX_RECHECKS = 100;
const LABEL = "needs-rebase";
const EXEMPTIONS = ".github/TRIAGE_EXEMPTIONS.td";
const LIMIT_COMMENT = "Closing: CONTRIBUTING.md allows 3 open PRs per author. Get one merged or closed, then reopen this.";
const CONFLICT_COMMENT = "Closing: this PR has conflicted with main for 7 days without activity. Rebase and reopen it when you are ready.";
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

export function parseExemptions(text) {
  const entries = text.split("\n").map(line => line.trim().toLowerCase())
    .filter(line => line && !line.startsWith("#"));
  if (!entries.length || entries.some(line => !/^[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9])){0,38}$/.test(line))) {
    throw new Error(`Missing or malformed ${EXEMPTIONS}; refusing to enforce limits`);
  }
  return new Set(entries);
}

const author = pr => pr.user?.login?.toLowerCase();
const exempt = (pr, exemptions) => !author(pr) || pr.user.type === "Bot" || exemptions.has(author(pr));
const labeled = pr => pr.labels.some(label => label.name === LABEL);

export function conflictAction(pr, exemptions, now) {
  if (pr.state !== "open" || exempt(pr, exemptions)) return null;
  if (pr.mergeable === true && labeled(pr)) return "unlabel";
  if (pr.mergeable !== false) return null;
  if (!labeled(pr)) return "label";
  return now - Date.parse(pr.updated_at) > 7 * DAY ? "close-conflict" : null;
}

export function overLimit(pr, open, exemptions, reopened = false) {
  return pr.state === "open" && !exempt(pr, exemptions) && open.filter(other =>
    other.state === "open" && author(other) === author(pr) && other.number !== pr.number &&
    (reopened || other.number < pr.number)).length >= 3;
}

function sameRevision(before, after) {
  return before.head.sha === after.head.sha && before.base.ref === after.base.ref &&
    author(before) === author(after);
}

export async function readWithRetry(read, sleep = pause) {
  for (let attempt = 1; ; attempt++) {
    try {
      return await read();
    } catch (error) {
      const retryAfter = Number(error.response?.headers?.["retry-after"] || 0);
      const transient = error.status >= 500 || error.status === 429 ||
        ["ECONNRESET", "ETIMEDOUT", "EAI_AGAIN"].includes(error.code ?? error.cause?.code) ||
        (error.status === 403 && retryAfter > 0);
      if (!transient || attempt === 3 || retryAfter > 10) throw error;
      await sleep(Math.max(attempt, retryAfter) * 1000);
    }
  }
}

export async function run({ github, context, core, dryRun, now = Date.now(), sleep = pause }) {
  const repo = context.repo;
  const { pulls, issues, repos } = github.rest;
  const read = fn => readWithRetry(fn, sleep);
  const list = () => read(() => github.paginate(pulls.list, { ...repo, state: "open", per_page: 100 }));
  const exemptions = async () => {
    const { data } = await read(() => repos.getContent({ ...repo, path: EXEMPTIONS,
      ref: context.payload.repository.default_branch }));
    if (data.type !== "file" || data.encoding !== "base64") throw new Error(`Cannot read ${EXEMPTIONS}`);
    return parseExemptions(Buffer.from(data.content, "base64").toString("utf8"));
  };
  const get = async (number, waitForMergeability = false) => {
    for (let attempt = 1; ; attempt++) {
      const { data } = await read(() => pulls.get({ ...repo, pull_number: number }));
      if (!waitForMergeability || data.state !== "open" || data.mergeable != null || attempt === 3) return data;
      await sleep(1000 * attempt);
    }
  };
  let writes = 0;
  let rechecks = 0;
  const write = async (description, fn) => {
    writes++;
    core.info(`${dryRun ? "[dry run] would " : ""}${description}`);
    if (!dryRun) {
      await fn(); // Never replay a write after an ambiguous API failure.
      await sleep(1000);
    }
  };
  const skip = (number, reason) => core.info(`#${number}: skipped (${reason})`);
  const open = await list();
  const initialExemptions = await exemptions();
  const event = context.eventName === "pull_request_target";
  const reopened = event && context.payload.action === "reopened";
  const ordered = [...open].sort((a, b) => a.number - b.number);
  // Advance by less than the number of two-write closures the budget permits, so a capped
  // sweep still covers the whole list over successive days instead of starving its tail.
  const start = (Math.floor(now / DAY) * (MAX_WRITES / 2 - 1)) % (ordered.length || 1);
  const candidates = event ? [context.payload.pull_request] : [...ordered.slice(start), ...ordered.slice(0, start)];

  for (const listed of candidates) {
    const number = listed.number;
    if (exempt(listed, initialExemptions)) continue;
    if (rechecks >= MAX_RECHECKS || writes >= MAX_WRITES) {
      skip(number, "run budget exhausted");
      continue;
    }
    rechecks++;
    const snapshot = await get(number, !event);
    if (snapshot.state !== "open" || !sameRevision(listed, snapshot) || exempt(snapshot, initialExemptions)) {
      skip(number, "PR changed or is exempt");
      continue;
    }
    const action = overLimit(snapshot, open, initialExemptions, reopened) ? "close-limit" :
      event ? null : conflictAction(snapshot, initialExemptions, now);
    if (!action) {
      if (!event && snapshot.mergeable == null) skip(number, "mergeability still unknown");
      continue;
    }
    const closing = action.startsWith("close-");
    if (writes + (closing ? 2 : 1) > MAX_WRITES) {
      skip(number, "write budget exhausted");
      continue;
    }

    // Read the current author count and exemption list, then the PR itself immediately before writing.
    const currentOpen = action === "close-limit" ? await list() : open;
    const currentExemptions = await exemptions();
    const fresh = await get(number, action !== "close-limit");
    const stillEligible = action === "close-limit"
      ? overLimit(fresh, currentOpen, currentExemptions, reopened)
      : conflictAction(fresh, currentExemptions, now) === action;
    if (!sameRevision(snapshot, fresh) || snapshot.updated_at !== fresh.updated_at || !stillEligible) {
      skip(number, "PR or policy changed before write");
      continue;
    }
    const issue = { ...repo, issue_number: number };
    if (action === "label") {
      await write(`label #${number} ${LABEL}`, () => issues.addLabels({ ...issue, labels: [LABEL] }));
    } else if (action === "unlabel") {
      await write(`unlabel #${number} ${LABEL}`, () => issues.removeLabel({ ...issue, name: LABEL }));
    } else {
      // Close first so our own comment cannot reset the conflict activity clock. Recheck before
      // commenting too: a maintainer may have reopened the PR in the meantime.
      await write(`close #${number} (${action})`, () => pulls.update({ ...repo, pull_number: number, state: "closed" }));
      const commentExemptions = dryRun ? currentExemptions : await exemptions();
      const closed = dryRun ? fresh : await get(number);
      if ((!dryRun && closed.state !== "closed") || !sameRevision(fresh, closed) || exempt(closed, commentExemptions)) {
        skip(number, "PR changed before closure comment");
        continue;
      }
      await write(`comment on #${number}`, () => issues.createComment({ ...issue,
        body: action === "close-limit" ? LIMIT_COMMENT : CONFLICT_COMMENT }));
    }
  }
  core.info(`${candidates.length} candidates, ${rechecks} inspected, ${writes} ${dryRun ? "planned" : "attempted"} writes`);
}
