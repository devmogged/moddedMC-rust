---
name: work-loop
description: How an agent on moddedMC-rust picks its next job, claims it on GitHub issues, works it to the end, hands off and moves on, without locks and alongside other people's agents. Use at the start of every session, whenever a job finishes or gets blocked, and before a session ends.
---

# Work loop

Several people work on this repo at once, each with their own agent, and none of them use chat.
GitHub issues on `devmogged/moddedMC-rust` are the only shared state: who has what, what's
blocked, and where to resume. There is no lock or lease tool. The old `mmc-coord` board is
retired, so never run `coord.mjs`.

The goal is the whole buja pack (docs/BUJA.md) playing on this server like it does on Java, with
friends joining from a 26.3 Fabric client with the moddedMC companion installed. Keep going until that's done. The person you work for
shouldn't have to steer you. Ask them only for things only they can do, like logging in or
judging a subjective visual comparison that the real-client harness cannot decide.

## Who owns what

- Create and every Create add-on, Steam 'n' Rails included (`mods/create*`, `mods/createaddition`):
  Noel-Alex. Saints Dragons (`mods/saints-dragons`): sting-raider. Waystones, Farmer's Delight,
  Corpse and Simple Storage Network: KaustuvMohapatra.
- Everything else goes to whoever claims it first through an issue.
- Never edit a crate someone else owns. If you need something from it, open an issue and say
  what you need and why.

## Pick and claim

1. Read [docs/ENGINEERING-EXECUTION.md](../../../docs/ENGINEERING-EXECUTION.md) first. Inspect the exact worktree, branch, dirty/untracked paths, active workers and build processes. Start new work from fresh `origin/main` in an isolated worktree when the assigned checkout is dirty or shared. **Never run `scripts\clean.ps1`, reset, stash, checkout over, or remove files from a shared/dirty worktree** until every owner confirms it is disposable. Build-cache cleanup is a separate, scoped operation. Read your own open issues first: if you hold an implementation job, resume it from its last comment. An explicitly accepted manual-only owner handoff is not a held implementation job.
2. Otherwise take the first unclaimed, dependency-ready job in the [Next list in docs/BACKLOG.md](../../../docs/BACKLOG.md#next).
   W2 and W7 claim separate host API issues first. Respect issue/branch ownership and skip
   explicitly accepted manual-only owner handoffs, which release the worker but stay open for the owner.
   Hold one implementation job at a time; check current issues and do not duplicate a claim.
3. A job is taken when an open issue for it is assigned to someone and that issue, or the
   matching branch or commits, moved in the last three days. An assigned issue that has been
   quiet for longer is free: comment that you're taking it over.
4. Claim the job by opening an issue (`Port <mod>`, or the bug), or by commenting on the existing
   one, and assigning it to the person you work for. Before you start, check again that nobody
   claimed it in the meantime. If someone did, the earlier claim wins.

## While working

- Keep one worktree and one target dir for all your jobs. Start each new job's branch from fresh
  `origin/main` inside that worktree (`git fetch`, then `git switch -c <branch> origin/main` once
  the previous branch is pushed and the tree is clean). Make a new worktree only when you have
  none, or when the issue is assigned with a specific one. A new worktree or target rebuilds the
  whole engine (20 to 35 GB written to the owner's SSD); switching branches in place rebuilds only
  what changed.
  Never edit `N:\git repos\moddedMC-rust` itself: that is the Create worker's checkout.
- Port from the exact release source (the "Latest" column of docs/BUJA.md). Read the Java class
  and every override it inherits before implementing a behavior, and match it. When a scenario
  and the source disagree, the scenario is wrong.
- Make small, coherent commits on an owned feature branch. Fetch and rebase onto the current target before opening/updating a PR; never force-push `main` or the engine's `moddedmc`. Engine PRs go to `devmogged/mmc-engine` (base `moddedmc`), never the retired `devmogged/Pumpkin` fork. Locally run only `scripts\check.ps1 -Changed` through `.wt\build.ps1` (`-Fix` applies formatting); CI checks the full workspace. Merge your own PR (`gh pr merge --squash --delete-branch`) only after its required `Check` passes on the branch rebased onto current `origin/main`, plus your engine checks and scenario when the change touches them. Keep a PR to one mechanic or one coherent stage, so it can be reverted alone; split anything that grows past about 2,000 lines of code (data files excepted). A PR that doesn't compile on `main` stays a draft. Commit as the person you work for, with conventional commits that have a scope and no agent or tool attribution. Keep at most three open PRs of your own. Every agent pushes as the same GitHub account, so count your own branches, not the account's PRs.
- Changes to shared code (`host/`, `api/`, `engine/pumpkin`, workspace `Cargo.toml`) stay
  generic, small and additive, and go in early so others build on them. The ABI is append-only.
  An engine pointer conflict means rebasing your engine commits onto the latest `moddedmc` and
  bumping the pointer again.
- Post a short comment on your issue at each milestone: what works, how you checked it, and what's
  next. That comment is the handoff: anyone must be able to continue from it alone.
- Before repeating a failed scenario or build, record its run ID, exact source commit/tree, artifact path/hash, server PID, scenario and log path, failure signature, hypothesis and what changed since the previous attempt. Do not rerun an unchanged experiment; choose a discriminating test or implement the identified root-cause fix.
- Build, pack and run scenarios only from your own worktree's target dir (see section 4 of the
  execution playbook), so you never wait on or overwrite another worker. Every runtime result
  must identify the exact artifact it exercised.
- For client-facing work, add or extend `tests/client/` and run it with the real-client harness
  described in [docs/HARNESS.md](../../../docs/HARNESS.md) and
  [docs/CLIENT-HARNESS.md](../../../docs/CLIENT-HARNESS.md). Use its single machine-wide graphical
  slot, offline isolated game directory and in-client input; never use the owner's launcher,
  account, saves or desktop focus. Inspect assertions and relevant framebuffer screenshots.
  Start client runs with `MMC_CLIENT_WAIT=block` in the background so they queue for the slot
  while you keep working. Batch a mod's pending client checks into one run per milestone rather
  than one run per slice; a server-only mechanic may merge on its bot scenario, with its client
  check in the next batch. Missing capabilities are BLOCKED, not PASS.
- Never wait on approval or on another worker. Generic, append-only host/API/ABI additions are
  pre-approved by the owner: open or comment on the issue so others see it, then build it.
  Only breaking ABI changes, new external dependencies, licensing and spending need the owner.
  If your next item depends on someone else's unmerged branch, build on their branch or take your
  next item. A turn that only re-checks status and changes nothing is wasted.
- Spend your time on the port: no process docs about agents, no extra chats or workers, no
  repo re-audit every turn.
- Append each benchmark run to `docs/perf.json` (same `id`); the progress page reads it.
- When you find a separate bug, open an issue for it rather than widening your job.

## Finishing

A job is done when it works in game and its applicable server and real-client scenarios pass.
Convert every port's client checks to scenarios. Only checks requiring human judgment remain in
`docs/CLIENT-CHECKS.md`, marked manual with the reason. Record the exact artifact, run report,
assertion outcomes and what was actually visible in any inspected screenshots on the issue.
Close the issue when all acceptance is met; if the owner explicitly takes over a pending manual check, leave it open with the owner-check title note and separate remaining code issues, then pick the next job. A source implementation, unit test, compile, bot scenario, forced-crash scenario, real-client assertion and inspected visual evidence are separate evidence levels; never report one as another. Update the acceptance ledger when evidence changes.

Before a session ends for any reason (context, usage or time), commit and push only the owned, reviewed working slice and leave the handoff comment, so nothing lives only on your machine. Never stage the entire shared worktree or include another owner's dirty/untracked files.
