# moddedMC-rust

Minecraft Java 26.3 on a Rust server. A modded server requires the Fabric companion. Mods run on the server and supply client content as data. Keep changes small and measure hot paths before and after.

## Start here

- Follow [CONTRIBUTING.md](CONTRIBUTING.md) and the [execution playbook](docs/ENGINEERING-EXECUTION.md) for ownership, validation and delivery. Read [work-loop](.agents/skills/work-loop/SKILL.md) at session start, between jobs and before stopping.
- Check GitHub issues and active branches before claiming [the next job](docs/BACKLOG.md#next). Noel-Alex owns Create and its add-ons. Sting-raider owns Saints Dragons. Respect existing claims.
- Inspect the exact checkout first. Never clean, reset, stash or overwrite shared or dirty work. Isolate new work on fresh `origin/main`. Stop only processes you started, by the PID you recorded.
- Use the [triage playbook](.github/triage/PLAYBOOK.md) for broken servers and [optimise](.agents/skills/optimise/SKILL.md) for performance, memory, network, storage, boot, capacity or any `perf` PR.

## Host, API and mods

Read [Architecture](docs/ARCHITECTURE.md) and the [ABI reference](docs/MOD-ABI.md) before editing. For ports and the host or engine support they need, follow [port-mod](.agents/skills/port-mod/SKILL.md) and [Ports](docs/PORTS.md).

- Check the latest Modrinth or CurseForge release across all loaders and Minecraft versions. Use only that release’s behavior, data and permitted assets. Record its version in the crate description. Keep downloaded game files and restricted assets in ignored `cache/`.
- Keep mechanics in drop-in `.mmc` mods independent of Pumpkin and the server build. Expose generic operations through named, versioned interfaces requested before worlds load.
- The ABI is append-only. Preserve `origin/main` offsets when integrating concurrent changes. Append new fields at the end of `HostApi` or `ModApi`, update the ABI reference, rebuild consumers and build the integrated server before pushing.
- Commit engine changes in `engine/pumpkin`. Push and open PRs on [devmogged/mmc-engine](https://github.com/devmogged/mmc-engine) against `moddedmc`, then commit the pointer here. Run `git submodule sync` in older clones. Only humans submit upstream Pumpkin PRs.

## Verify and deliver

Run the [applicable checks](CONTRIBUTING.md#verify-your-change). Run client checks yourself. Turn port checks into [scenarios](tests/client/harness-smoke.txt) and inspect assertions and relevant screenshots with the [real-client harness](docs/CLIENT-HARNESS.md). Use its machine-wide slot and isolated offline Loom client. Never use the owner’s launcher, account, game directory, saves, input or focus. Keep captures and goldens in ignored `cache/`.

If an adapter is missing, mark the check **BLOCKED**, file an issue linked from [#1035](https://github.com/devmogged/moddedMC-rust/issues/1035) and continue independent work. Reserve [manual checks](docs/CLIENT-CHECKS.md) for human judgment and state why. Report the exact artifact, what passed, what you saw and what you skipped.

Own blockers through resolution. Coordinate with affected owners, land unrelated fixes in separate scoped PRs and rerun the full affected checks. Never weaken tests, bypass checks or merge over a developer’s change request. Leave `outside-contributor` review and merging to the coordinator. Never add `reviewed` or enable auto-merge on those PRs.

Use the human author’s name and the [PR template](.github/pull_request_template.md). Omit agent attribution and co-author lines. Only write a bare `@login` if you intend to notify someone.
