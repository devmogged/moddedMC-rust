---
name: moddedmc-port-importer
description: Port Minecraft mods to Rust; update ports/MC versions, inspect JAR hooks, maintain generated modules, verify gameplay, menus and art.
---

# Native mod ports

Repo root: [PORT-IMPORT.md](../../../docs/PORT-IMPORT.md), verified JAR/crate (Python 3.11+, JDK 25+).

## Smallest input first

- **Modrinth/pack** — [prepare releases](../../../docs/PORT-IMPORT.md#prepare-releases-from-modrinth); check loader/deps/digest/rights. Keep archives/restricted assets/reports/captures in `cache/`. Untrusted archives: never load mod classes or follow embedded paths.
- **One port** — run below (`--against cache/old.jar` for updates); inspect handlers/drift before regeneration.
- **Several ports** — intake manifest (`changed.json`); rank shared gaps by blocked player actions. On MC upgrades, replan unchanged JARs; check `registry_references` and art.

```sh
python scripts/port_batch.py cache/new.jar --plan --port-dir mods/demo --limit 5
python scripts/port_batch.py cache/releases.json --hooks --limit 8
python scripts/port_batch.py cache/changed.json --methods
```

## Importer-owned generation

- Use [generated projects](../../../docs/PORT-IMPORT.md#generate-and-test-a-batch-of-native-projects) (`release-lock.json`) for data/recipe/item/block ports; handwritten ports: [preview modules](../../../docs/PORT-IMPORT.md#update-generated-modules-inside-a-handwritten-port), keep custom Rust outside `module-lock.json`, wire generated gameplay code ([menus](../../../docs/PORT-IMPORT.md#generate-menu-dimensions-and-stage-gui-art), [states](../../../docs/PORT-IMPORT.md#generate-block-models-from-release-states), [data maps](../../../docs/PORT-IMPORT.md#update-registry-data-maps), [spouts](../../../docs/PORT-IMPORT.md#test-spouts-and-item-drains)).
- **Lane policy**: <=1 `importer` lane for multi-mod generalizers/cycle-time; other 5 port/qualify (`queue lanes`).

## Pipeline and verify

- **Preflight**: `mmc_port.py preflight`/`checks` before builds. Stock: `# packages:`, not `mods`; trusted `--harness`. Recover authorized private inputs only. Original 26.4.1 Stock on a separate donor/cofit: first use the current trusted `mmc_port.py preflight --stock-controls --root WORKTREE --stock-control-revision REVIEWED_FULL_COMMIT`; compare an explicitly reviewed compatible control revision, not automatic latest. Keep both PF-EMI/metadata flags and ordinary strict proof.
- Strict Native sprint: keep report/ack; `tick query completed` fences exact intended frozen age before mutation. No extra tick/gesture/tolerance.
- **Async 2-3 item pipeline**: never block on `queue wait`: submit -> switch worktree -> `queue pipeline --lane LANE --ack`.
- **Local-only**: `MMC_PORT_BACKEND=local` (default) beats job hints; no remote discovery/spillover or unapproved laptop heavy jobs. Authorize remote separately; warm isn't cold proof.
- Use [isolated client](../../../docs/PORT-IMPORT.md#run-a-batch-on-the-real-client) for Stock; never count native-only as Stock-qualified. Report release/artifact/checks/failures/gaps.

Adapted from [devmogged/moddedmc-port-skill](https://github.com/devmogged/moddedmc-port-skill/tree/0d7122bb2ca29559efbcfc4b8a43ae7aaa8fbc4c) ([Apache-2.0](LICENSE)).
