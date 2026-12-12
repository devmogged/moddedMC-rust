---
name: work-loop
description: How an agent on moddedMC-rust picks its next job, claims it on GitHub issues, works it to the end, hands off and moves on, without locks and alongside other people's agents. Use at the start of every session, whenever a job finishes or gets blocked, and before a session ends.
---

# Work loop

Work toward [BUJA](../../../docs/BUJA.md) parity on Java 26.3 with the Fabric companion. Use [GitHub issues](https://github.com/devmogged/moddedMC-rust/issues) for ownership, blockers and handoffs. The old `mmc-coord` board is retired. Never run `coord.mjs`.

## Pick and claim

1. Read the [execution playbook](../../../docs/ENGINEERING-EXECUTION.md) and check the exact worktree, processes and owners. Preserve shared or dirty work. Start independent work in an isolated worktree from fresh `origin/main`. Never edit the Create worker’s checkout at `N:\git repos\moddedMC-rust`.
2. Resume your assigned implementation from its last issue comment. Hold one job at a time. An explicitly accepted manual-only handoff releases the worker.
3. Otherwise take the first unclaimed, dependency-ready [Next task](../../../docs/BACKLOG.md#next). Noel-Alex owns Create and all add-ons including Steam ’n’ Rails. Sting-raider owns Saints Dragons. Claim optimization areas on [#2505](https://github.com/devmogged/moddedMC-rust/issues/2505) and ask on the area issue before editing. Request changes to another owner’s crate through an issue.
4. An assigned open issue is taken if the issue, matching branch or commits moved within three days. Comment before taking over a stale assignment. Open or comment on the issue, assign it to the human you work for and recheck for concurrent claims. The earliest claim wins.

## Implement and verify

- Keep one mechanic per PR, roughly 2,000 code lines at most. Generic append-only host, API and ABI work is pre-approved after filing the coordination issue. Get approval for breaking ABI changes, dependencies, licensing or spending. Track unrelated bugs separately.
- For ports, follow [port-mod](../port-mod/SKILL.md). Recheck the pinned release and read the original class and inherited overrides. Correct scenarios that disagree with source. Keep shared changes generic, additive and early. If blocked on a branch, build on it or advance independent work.
- Follow [one validation gate per worktree](../../../docs/ENGINEERING-EXECUTION.md#4-one-validation-gate-per-worktree), including preflight, artifact checks and failure records. Reuse one worktree, target and `pack` profile across jobs. Iterate with `cargo check`. Run the changed-crate gate through the build wrapper and batch scenarios on one build. Append benchmark runs to `docs/perf.json` under the same `id`.
- Run [client scenarios](../../../docs/CLIENT-HARNESS.md) yourself in the isolated graphical slot. Queue with `MMC_CLIENT_WAIT=block` and batch by milestone. Inspect assertions and framebuffer screenshots. Bot evidence suffices for server-only changes. Missing automation is **BLOCKED**. Only human judgment belongs in [manual checks](../../../docs/CLIENT-CHECKS.md), with a reason.
- Keep focus on the assigned work. Avoid extra chats, workers, process documents and repeated audits. Ask the owner only for decisions or access you cannot supply.

## Finish and hand off

Follow the [delivery rules](../../../docs/ENGINEERING-EXECUTION.md#6-deliver-and-hand-off) and [PR rules](../../../CONTRIBUTING.md#open-a-pull-request). Rebase on the target and never force-push `main` or `moddedmc`. Resolve engine pointer conflicts by rebasing engine changes on the latest `moddedmc` and updating the pointer. Bump it only when needed.

Post an issue handoff at each milestone with the exact changes, checks, observations, blockers and next step. Update the acceptance ledger as evidence changes. Close only once applicable gameplay and client checks pass. If the owner explicitly accepts a manual check, leave the issue open with an owner-check title note and separate remaining code issues. Then continue to the next job.

Before ending a session, review, commit and push only the owned slice and leave the handoff comment. Never stage the whole shared checkout or another owner’s work.
