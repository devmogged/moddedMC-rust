# Engineering execution and delivery

Use this with [Contributing](../CONTRIBUTING.md) when coordinating changes, running builds and handing off work.

## 1. Check the worktree

Check the repository root, worktree path, branch, HEAD, upstream divergence, status (including untracked files) and diff summary. Fetch the target branch. Check relevant issues, PRs, active workers, build and server processes, existing evidence and the latest handoff. Confirm who owns each affected path before editing.

Preserve shared and dirty checkouts. Never clean, reset, switch branches, stash, restore over changes, delete files or stage in bulk there. Start independent work in a clean worktree from current `origin/main`. Clean only a verified, unused, ignored artifact path. Stop only your own processes by recorded PID.

## 2. Coordinate changes

Give each worker one feature or fixture set with explicit paths. One integration owner coordinates shared API, host, Pumpkin, workspace, packer and runner changes, dependency order and acceptance records. Request shared changes on the issue. Check capacity and reuse available workers before starting more. Confirm a worker actually started before assigning dependent work.

Prioritize reproducible correctness, data-loss and security defects, then shared blockers and complete gameplay features. Optimize measured workloads with matching behavior. If blocked, document the dependency, coordinate a fix and continue independent work.

## 3. Define acceptance

Compare with the exact upstream release. Identify the behavior to reproduce, affected scenarios and evidence needed. Keep source inspection, implementation, unit tests, builds, gameplay, persistence, real-client checks and delivery distinct. Record results per capability. A graceful restart cannot demonstrate crash recovery.

For inventories, menus, storage, recovery and drops, identify the owner of every item at each boundary. Check the exact prior state and reject stale or ambiguous identities. Record durable intent before irreversible effects. Verify conservation by item ID, components and count across source, destination, cursor, overflow, entities and journal. Exercise competing writers, two players, unload, restart and real termination where relevant. Repeat recovery to prove idempotence.

## 4. One validation gate per worktree

Run `scripts\preflight.ps1 -Build` (`-Client` for client work). Use one Cargo target and profile per worktree. On the shared build machine use `CARGO_TARGET_DIR=N:\mmc-target\<worktree-name>` and `CARGO_BUILD_JOBS=8`. Reserve `N:\mmc-target\shared` for the main Create worker. Reuse your target across jobs.

1. Freeze inputs. Record HEAD, diff hash and engine gitlink. Run focused tests first, then the [required checks](../CONTRIBUTING.md#verify-your-change). Test each affected crate with `cargo test -p <crate>` on the current base before opening a PR.
2. Package once. Record build command, artifact path, size and SHA-256. For a prebuilt server from `scripts\shared-server.ps1`, identify its `manifest.json`. Verify the DLL in each `.mmc` matches the build if a target was shared.
3. Run affected [scenarios](HARNESS.md) against that build with explicit `-Exe` and `-BotExe`, separate run directories and unique server and resource-pack ports. Record the start time, PID, run ID, scenario and logs. Retain failed logs.
4. For client behavior use the [isolated client](CLIENT-HARNESS.md). Fix world, weather, lighting and camera for visual comparisons. Wait for terrain, hide unrelated HUD and inspect assertions and screenshots. Record the report path and observations.

In PowerShell 5.1 pass child options through the build wrapper’s `-Rest` array, for example `& ..\build.ps1 -Command cargo -Rest @('build', '-p', 'counter', '--locked')`. Avoid redirecting native stderr under `$ErrorActionPreference = 'Stop'`. Use `$PSScriptRoot` after the parameter block.

## 5. Diagnose failures

Find the first failing boundary and record its error, relevant log lines and observed state. Check the launched binary, mod hashes, fixture prerequisites and world before changing code. Write down one hypothesis, the smallest test that distinguishes it, what changed since the last attempt and the result. Rerun after a changed input or to verify reproducibility. Fix the cause and rerun the regression and affected checks. Never relax an assertion to make a failure disappear.

## 6. Deliver and hand off

- Stage only owned paths and inspect the complete staged diff. Use a scoped conventional commit under the human maintainer’s name. Rebase on the current target, resolve conflicts without overwriting others and rerun affected checks.
- Use the [PR template](../.github/pull_request_template.md). Include the issue, approvals, reproduction, cause, change, evidence and gaps. Keep blocked builds in draft with the failing dependency and owner. Never bypass **Check**, engine checks or requested changes.
- Use the merge queue or merge-commit auto-merge for eligible work after local checks pass. The coordinator handles engine, API, host, protocol, saves, CI, release and outside-contributor PRs.
- At milestones and before switching jobs, update the issue and acceptance record with changed paths, source release, commit or PR, engine revision, exact artifact, scenario, client type, logs and observed result. Identify unverified behavior, blocker, owner and next step. Close only when acceptance is met.

## Finite qualification on one shared Linux runtime

One operator owns the official Colab MCP connection, shared build output, and the real-client slot. Other owners implement, review, and diagnose failures without taking the runtime. Do not run builds on the controller laptop, start a second VM, or use keepalives. The goal is completed **existing player mechanics** on protected main, not six busy agents, commits or test counts.

**Build once; release the checkout before the batch finishes.** For independent Native gameplay with an already tested immutable kit, run `python3 scripts/native_batch.py <reviewed-local-plan.json> --pwsh /absolute/path/to/pwsh --jobs 3` through the existing executor. Use the concurrency actually measured safe on this machine; do not overlap a heavy link with timing-sensitive gameplay. Pass `--keep` only when retained worlds are needed to diagnose a paid interaction or restart. Archive the relevant evidence and remove only owned, finished runs under the existing disk policy.

A version-1 plan is data, not shell. Use exact local pins and the intended asset mode, never substitute a convenient kit or release:

```json
{
  "version": 1,
  "revision": "<40-character reviewed fixture and runner commit>",
  "pwsh_sha256": "<64 hex of trusted installed PowerShell 7 executable>",
  "server": {"path": "/<immutable-kit>/pack-dev", "sha256": "<64 hex>"},
  "bot": {"path": "/<immutable-kit>/moddedmc-bot", "sha256": "<64 hex>"},
  "mods_directory": "/<immutable-mods>",
  "packages": {"create.mmc": "<64 hex>"},
  "asset_jars": [],
  "cases": [{"name": "ws3-train-schedule", "seed": 20261210, "port": 33990}]
}
```

`asset_jars: []` explicitly selects packaged-only mode. If the original test needs release JARs, supply the ordered, authorized `{"path": "/absolute/path/to/existing.jar", "sha256": "<64 hex>"}` pins; unpinned ambient candidates are refused. Do not change asset mode to obtain a pass. Keep secrets, raw archives and private machine paths out of Git. Explicit assets are checked against each actual case directory's ancestor caches before and after execution. Match an authored fixture seed exactly; only choose a seed when the fixture does not declare one. Each port reserves its adjacent resource-pack port. The coordinator allocates nonoverlapping ranges across batches.

The command admits the complete plan before any game: verifies the resolved PowerShell executable's digest and version, then runs the real runner self-test, verifies package and binary pins, and extracts **only** the tracked runner, scenarios, shared steps and config inputs from the named local Git commit. Bytes are materialized from Git objects under ignored `run/native-batches/<plan digest>/snapshot`, not the working tree; no checkout, worktree, dependency fetch or duplicate artifact cache is required. Every fixture must declare exactly the supplied package set before its first start, to avoid preloading undeclared or late mods. This first version rejects implicit dependencies, late mod declarations and datapack directories; use the normal runner for those instead of weakening the check. No wildcard experiment matching. Do not overwrite or rebuild the referenced kit while any child is live. Use a reviewed revision containing the explicit-input runner fix: an earlier runner may still consult the enclosing Git checkout even with caching disabled. The checkout may serve a different reviewed source revision **after** `admitted.json` appears. Other commands that still read that checkout (including graphical launchers/Gradle) must finish before *their* source changes.

A finite worker pool starts the next eligible case as a slot frees. Every case retains its own command output and PID/start/result, isolated world and ports. A failed check does not invalidate independent passes; input drift invalidates the batch. An absent terminal is **unknown**, not pass or permission to replay. Identical plan admission is exclusive. If a preflight receipt already exists, inspect it; after correcting a verified infrastructure failure, use a freshly reviewed plan/port allocation, never an automatic retry. The result is a Native runner outcome only, not stock, paid/cold, or a ledger tick. Before staging another wave, identify the first failing boundary and whether the fix is fixture, runner, or product. Batch changed cases only. Leave a real successor runnable while reviewing logs; no rerunning greens or serial per-test MCP calls.

For a stock client, preserve its one graphical slot, fixed launcher and same-generation startup/menu/player observations; validate the *selected* offline artifacts and exact pinned runtime, not only cache filenames or a Gradle dependency listing. Pure JDK/unit work can overlap when its inputs are isolated and load is compatible. Do not wait for an unrelated source edit, CI completion or the next supervisor wake. The case owner diagnoses a concrete first failure and prepares a targeted correction without asking the operator to restate it. Escalate a change of scope, rights, cost, shared ABI or safety; do not request six acknowledgments of a decision already made. Send one batch summary and actionable failures, not repeated status handoffs. Reserve the next scarce graphical slot for the eligible test nearest a protected existing-row close; a long Native matrix is not a reason to make that slot wait when source and capacity are isolated. Publish the coherent verified slice normally under branch protection; the next real job need not wait for CI. Track ready→admitted, admitted→first real player action, executor-slot occupancy, setup failures and protected existing-row closures separately; do not report job wall-time as CPU use.

Acceptance: after one real compatible batch is admitted, no per-case operator dispatches or checkout holds. Verify that switching the main qualification source cannot change captured inputs; no wrong-reference run, duplicate, cached pass or false green on a mixed batch. A missing tool, changed kit or incomplete fixture closure must fail before the first game. Run `python3 -B -m unittest discover -s scripts -p test_native_batch.py -v` with the verified PowerShell 7 on PATH; the transcript test exercises the real scenario runner, not game parity. Then compare the next two real batches to matched prior footprints: existing-row closures and ready-to-first-game latency first, not the number of processes.
