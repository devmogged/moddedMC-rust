# Engineering execution and delivery

Use with [Contributing](../CONTRIBUTING.md).

## 1. Check the worktree

Check repo/worktree paths, branch, HEAD, upstream divergence, status (incl. untracked) and diff summary. Fetch target; check issues, PRs, active workers, build/server processes, evidence, latest handoff and path ownership before editing.

Never clean, reset, switch, stash, restore over changes, delete or bulk-stage in a shared or dirty checkout. Start independent work in a clean worktree from current `origin/main`. Clean only verified unused ignored artifacts; stop only your own recorded PIDs.

## 2. Coordinate changes

Assign one feature/fixture set with explicit paths per worker. One integration owner coordinates shared API, host, Pumpkin, workspace, packer, runner, dependencies and acceptance records. Request shared changes on issue. Check capacity/reuse workers; confirm actual start before dependent work.

Prioritize reproducible correctness, data-loss and security defects, then shared blockers and complete gameplay. Optimize measured workloads with matching behavior. Document blockers, coordinate fixes, continue independent work.

## 3. Define acceptance

Compare exact upstream release; define behavior, scenarios and evidence. Separate inspection, implementation, unit tests, builds, gameplay, persistence, real-client checks and delivery. Record per capability. Graceful restart is not crash recovery.

For inventories, menus, storage, recovery and drops, identify each item owner per boundary; check exact prior state, reject stale/ambiguous identities. Record durable intent before irreversible effects. Verify conservation by ID, components and count across source, destination, cursor, overflow, entities and journal. Exercise competing writers, two players, unload, restart and real termination as relevant. Repeat recovery to prove idempotence.

## 4. One validation gate per worktree

Run `scripts\preflight.ps1 -Build` (`-Client` for client work). Reuse one Cargo target/profile per worktree. Shared build machine: `CARGO_TARGET_DIR=N:\mmc-target\<worktree-name>`, `CARGO_BUILD_JOBS=8`; reserve `N:\mmc-target\shared` for main Create worker.

1. Freeze inputs: HEAD, diff hash, engine gitlink. Focused tests first, then [required checks](../CONTRIBUTING.md#verify-your-change). Test each affected crate with `cargo test -p <crate>` on current base before PR.
2. Package once; record command, artifact path, size and SHA-256. For a prebuilt server from `scripts\shared-server.ps1` identify its `manifest.json`. Verify each `.mmc` DLL matches the build when sharing targets.
3. Run affected [scenarios](HARNESS.md) on that build with explicit `-Exe` and `-BotExe`, separate run dirs and unique server/resource-pack ports. Record start, PID, run ID, scenario and logs; retain failed logs.
4. [Isolated client](CLIENT-HARNESS.md) for client behavior. Fix world, weather, lighting, camera for visuals; wait for terrain, hide unrelated HUD, inspect assertions/screenshots, record report path and observations.

For PowerShell 5.1 pass child options via wrapper `-Rest`: `& ..\build.ps1 -Command cargo -Rest @('build', '-p', 'counter', '--locked')`. Avoid redirecting native stderr under `$ErrorActionPreference = 'Stop'`; use `$PSScriptRoot` after parameters.

Finite Linux Native batches: [native_batch.py](../scripts/native_batch.py) (`--help`, `--pwsh`, measured `--jobs`) and [tests](../scripts/test_native_batch.py). Review v1 local JSON: exact commit, trusted PowerShell 7/server/bot/package hashes, explicit authorized JAR pins or packaged-only, authored seeds, disjoint server/adjacent ports. After `admitted.json` freezes tracked inputs, another checkout revision may serve independent work. Never mutate live kits, overlap heavy links or switch source under graphical jobs. Implicit/late mods or datapacks: ordinary runner. One operator; no laptop build, extra VM or keepalive. Use `--keep` for physical diagnosis; inspect per-case receipts/logs, final integrity. No duplicate plan or green replay; diagnose unknowns before retry. Runner pass alone isn't stock/paid/cold/ledger proof.

## 5. Diagnose failures

Record first failing boundary, error, logs and state. Check actual binary, mod hashes, fixture prerequisites and world before editing. Record hypothesis, smallest distinguishing test, changed input and result. Rerun after changed input or to verify reproducibility. Fix cause, rerun regression/affected checks; never relax assertions to hide failure.

## 6. Deliver and hand off

- Stage only owned paths; inspect complete staged diff. Scoped conventional commit under human maintainer's name. Rebase on current target, resolve conflicts without overwriting others and rerun affected checks.
- Use [PR template](../.github/pull_request_template.md): issue, approvals, reproduction, cause, change, evidence and gaps. Blocked builds stay draft with failing dependency and owner. Never bypass **Check**, engine checks or requested changes.
- Use merge queue or merge-commit auto-merge for eligible work after local checks pass. Coordinator handles engine, API, host, protocol, saves, CI, release and outside-contributor PRs.
- At milestones/before switching update issue and acceptance record: changed paths, release, commit/PR, engine revision, exact artifact, scenario, client type, logs, observed result. Identify unverified behavior, blocker, owner and next step. Close only on acceptance.
