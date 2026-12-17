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

For a Windows runner handoff, record the tracked `engine` tree (mode `040000`) separately from the `engine/pumpkin` submodule gitlink (mode `160000`, declared in `.gitmodules`), plus the SDK tree and accepted host/bot hashes. Compare the checkout's actual nested HEAD with its own root gitlink before building. Launch only from the verified, versioned handoff path, never the rotating Cargo output. From the artifact owner's repo root, run `python scripts/verify_runtime_receipt.py <receipt.json> --base <target-commit>`. Rerun after a host-affecting base change; docs-only and separately packaged mod changes do not establish a new host build requirement, and matching host bytes do not certify mod or visual acceptance.

For a runner preflight, use the same accepted receipt for both the check and the launch paths:

```powershell
python scripts/verify_runtime_receipt.py handoff.json --base origin/main
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```

The receipt names the full build commit, submodule pin, SDK tree, versioned target directory and expected host/bot SHA-256 values. See the script's header for optional mod archive and DLL fields. The check reports JSON phase `artifact_preflight`: `ready` (exit 0), `stale_inputs` (1) or `blocked` (2). It never runs gameplay. Keep setup timeouts and gameplay failures separate from preflight results.

## 5. Diagnose failures

Find the first failing boundary and record its error, relevant log lines and observed state. Check the launched binary, mod hashes, fixture prerequisites and world before changing code. Write down one hypothesis, the smallest test that distinguishes it, what changed since the last attempt and the result. Rerun after a changed input or to verify reproducibility. Fix the cause and rerun the regression and affected checks. Never relax an assertion to make a failure disappear.

## 6. Deliver and hand off

- Stage only owned paths and inspect the complete staged diff. Use a scoped conventional commit under the human maintainer’s name. Rebase on the current target, resolve conflicts without overwriting others and rerun affected checks.
- Use the [PR template](../.github/pull_request_template.md). Include the issue, approvals, reproduction, cause, change, evidence and gaps. Keep blocked builds in draft with the failing dependency and owner. Never bypass **Check**, engine checks or requested changes.
- Use the merge queue or merge-commit auto-merge for eligible work after local checks pass. The coordinator handles engine, API, host, protocol, saves, CI, release and outside-contributor PRs.
- At milestones and before switching jobs, update the issue and acceptance record with changed paths, source release, commit or PR, engine revision, exact artifact, scenario, client type, logs and observed result. Identify unverified behavior, blocker, owner and next step. Close only when acceptance is met.
