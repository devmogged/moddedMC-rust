---
name: moddedmc-port-importer
description: Port Minecraft mods to native Rust, update ports/MC versions, inspect JAR hooks, maintain generated modules, or verify gameplay, menus and art.
---

# Native mod ports

From repo root, use [PORT-IMPORT.md](../../../docs/PORT-IMPORT.md) with a verified JAR and crate (Python 3.11+, JDK 25+).

## Start with the smallest input

- **Modrinth/pack** — [prepare releases](../../../docs/PORT-IMPORT.md#prepare-releases-from-modrinth); check loader, deps, digest and rights. Keep archives, restricted assets, reports and captures in `cache/`. Treat archives as untrusted; never load mod classes or follow embedded paths.
- **One port** — run below (`--against cache/old.jar` for updates); inspect handlers and drift before regenerating.
- **Several ports** — use the intake manifest (`changed.json`), rank shared gaps by blocked player actions, and on MC upgrades rerun plans on unchanged JARs to check `registry_references` and art.

```sh
python scripts/port_batch.py cache/new.jar --plan --port-dir mods/demo --limit 5
python scripts/port_batch.py cache/releases.json --hooks --limit 8
python scripts/port_batch.py cache/changed.json --methods
```

## Generate what the importer owns

- Use [generated projects](../../../docs/PORT-IMPORT.md#generate-and-test-a-batch-of-native-projects) (`release-lock.json`) for data/recipe/item/block ports. In handwritten ports, [preview modules](../../../docs/PORT-IMPORT.md#update-generated-modules-inside-a-handwritten-port), keep custom Rust outside `module-lock.json`, and wire generated code into gameplay ([menus](../../../docs/PORT-IMPORT.md#generate-menu-dimensions-and-stage-gui-art), [states](../../../docs/PORT-IMPORT.md#generate-block-models-from-release-states), [data maps](../../../docs/PORT-IMPORT.md#update-registry-data-maps), [spouts](../../../docs/PORT-IMPORT.md#test-spouts-and-item-drains)).
- **Lane policy**: <=1 `importer` lane on multi-mod generalizers/cycle-time; the other 5 port and qualify (`queue lanes`).

## Pipeline and verify

- **Preflight**: `mmc_port.py preflight` / `checks` before builds. Stock: `# packages:`, not `mods`; use trusted `--harness`. Recover authorized private inputs only.
- **Native paid timing**: an online sprint report is not a frozen boundary. For each measured strict tick window, keep its report/acknowledgement and use a distinct read-only `tick query completed` receipt for the exact intended absolute age before the next mutation; see [timing](../../../docs/PORT-IMPORT.md#dispatch-an-admitted-cohort). No extra tick, repeated gesture or clock tolerance.
- **Async 2-3 item pipeline**: never block on `queue wait`; submit -> switch worktree -> `queue pipeline --lane LANE --ack`.
- **Local-only**: `MMC_PORT_BACKEND=local` (default) beats job hints; no remote discovery/spillover or unapproved laptop heavy jobs. Authorize remote separately; warm isn't cold proof.
- Use the [isolated client](../../../docs/PORT-IMPORT.md#run-a-batch-on-the-real-client) for stock qualification; never count native-only passes as stock-qualified. Report release, artifact, checks, failures and gaps.

Adapted from [devmogged/moddedmc-port-skill](https://github.com/devmogged/moddedmc-port-skill/tree/0d7122bb2ca29559efbcfc4b8a43ae7aaa8fbc4c) ([Apache-2.0](LICENSE)).
