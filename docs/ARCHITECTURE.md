# Architecture

moddedMC-rust is Pumpkin (a Rust Minecraft Java server, our fork) plus a content host. All Rust mods, including [ports](PORTS.md), are native libraries packaged as `.mmc` files. They use a stable C ABI with named, versioned interfaces. A server upgrade can keep an existing mod binary by serving the versions it requires. Players join modded servers with Fabric 26.3 and the [moddedMC companion](COMPANION.md). Servers with no loaded mods still accept vanilla clients. The plan for the companion, storage, app and agent is in [ROADMAP.md](ROADMAP.md).

## Layout

| Path | What | License |
| --- | --- | --- |
| `engine/pumpkin` | Our Pumpkin fork: submodule on `devmogged/mmc-engine`, branch `moddedmc`. Engine changes are commits there. | GPL-3.0 |
| `engine/Cargo.toml` | The engine workspace: Pumpkin as path dependencies, Pumpkin's lints and profiles, and the fast `pack` profile. | GPL-3.0 |
| `engine/moddedmc-host` | Content host linked into the server: mod loader, host side of the ABI, registry, persistence, batched ticks, block events. | GPL-3.0 |
| `companion/` | Fabric 26.3 client companion and its protocol tests. See the [port client gaps](COMPANION-GAPS.md). | MIT OR Apache-2.0 |
| `engine/moddedmc-bot` | Headless Java client for scenario tests (join flow from Pumpkin's `pumpkin-tester`). | GPL-3.0 |
| `engine/packs/dev` | Stock server binary used by every pack, with Pumpkin and the content host. | GPL-3.0 |
| `api/` | `moddedmc-api`: the stable C ABI (`api/src/abi.rs`) and the Rust SDK drop-in mods use. No server code inside. | MIT OR Apache-2.0 |
| `mods/*` | Drop-in Rust mods (`cdylib`), packed to `.mmc` by `scripts/pack-mod.ps1`. | Per mod |
| `recompiler/` | Fabric JAR converter: `fabric-shim` (Java), `fabric-host` (the ABI mod that runs TeaVM output), `build-mod.ps1`. | MIT OR Apache-2.0 |
| `host/` | `moddedmc`, the host app (server folder + tunnel). | MIT OR Apache-2.0 |
| `scripts/` | `engine.ps1 build`, `pack-mod.ps1`, `scenario.ps1` (console + bot test runner), `host-check.ps1`, `boot-measure.ps1`. | |
| `tests/scenarios`, `tests/bench`, `tests/oracle` | Scenario files for acceptance tests, benchmarks and the Fabric oracle. | |

There are two Cargo workspaces. `engine/` builds the server with Pumpkin's lints and profiles; `scripts\engine.ps1 build` produces `engine\target\pack\pack-dev.exe`. The root workspace builds everything that only talks to the server through the ABI: `api`, `mods/*`, `recompiler/fabric-host` and `host`. Nothing in the root workspace has to match the server's build.

## Engine changes (devmogged/mmc-engine, branch `moddedmc`)

1. **Embedding** (`crates/pumpkin`). `pumpkin::run(Launch)` starts the server. The pack binary uses `before_world_open` to load libraries and freeze real content against the configured world folder. `on_server_created` installs the commands and attaches the host event handlers. The stock Pumpkin binary uses `Launch::default()`.
2. **`/forceload` fix**: forced chunks also take a chunk-load ticket (upstream only marked them active, so they never loaded). Upstreamable as is.
3. **Dialog serialization** (`pumpkin-protocol/src/java/client/dialog.rs`): plugin-built Java dialogs are written in vanilla's network form (field names read from the 26.3 `net.minecraft.server.dialog` classes). Upstream returned an error that `try_send_packet` dropped. Inputs and item bodies are still left out.
4. **Custom data write-through** (`World::set_block_entity_custom_data`): a write also updates the chunk's saved block-entity NBT and marks the chunk dirty. Upstream copies live block entities back into the chunk only in `save_block_entities`, and on player-leave unload the chunk has often already been written and dropped by then, so changes were lost. The same race still affects vanilla block-entity data (e.g. barrel contents); that is an upstream issue to report.
5. **Client information** (`pumpkin-protocol`): reads `particle_status`, which 1.21.2+ clients send.

## Mods

The full contract is [MOD-ABI.md](MOD-ABI.md). In short:

- **Loading.** At startup the host reads `mods/` (relative to the server folder). A `.mmc` is a zip of `mod.json` and one library per platform; the host extracts the one for this machine to `mods/.cache/<name>-<hash>.<ext>` and loads it. A `.jar` is converted once by `recompiler/build-mod.ps1` into the same cache. A bare `.dll`/`.so`/`.dylib` is loaded as is. A bad mod is logged and skipped; the others still load.
- **Handshake.** A library exports `MODDEDMC_ABI` (the major version), `MODDEDMC_ID` and `moddedmc_mod`. The host checks the version, creates `config/<id>/`, and passes the host table to `moddedmc_mod`. The mod checks its required interfaces and returns its callback table or refuses startup.
- **Boundary.** Only `#[repr(C)]` values and `extern "C"` functions cross. Strings and bytes are borrowed for one call; bytes going back are copied through a sink. Neither side frees the other's memory, so each library can use its own Rust version, std and allocator.
- **Players** are opaque handles valid for one call. Mods act through host functions (`give_block`, `teleport`, `show_menu`, ...), which run server code, so there is no question of which copy of Tokio or `tracing` a mod is using.
- **Panics.** The SDK wraps every callback in `catch_unwind`, logs the panic through the host and returns a neutral result. Unwinding across `extern "C"` would abort the server.
- **Unloading.** Libraries stay loaded until the process exits.

## Content host

The [real content path](CONTENT.md) freezes blocks, states and item definitions before worlds open. The host stages their definitions and builds the Java resource pack. Mods use named C tables for placement, ordered world events, batched world access, block entity NBT and signed display rotation. The legacy path below still serves Counter and Wayshrine.

- **Registration.** On the first server tick the host calls each mod's `register` with a staging registry; blocks, block entities and commands are committed only if it returns success. Legacy commands are open root literals. The commands interface adds typed arguments and operator permissions.
- **Identity and state.** A custom block is a vanilla stand-in block with a block entity (barrel, dropper, dispenser). The host stores `moddedmc:{id, v, s}` (block id, state layout version, state bytes) as custom data on the stand-in's block entity, which Pumpkin already saves with the chunk. An ordinary barrel has no such data and stays vanilla.
- **Items.** A placing item is the stand-in item with custom data `moddedmc:block = "<id>"`. Breaking a custom block drops that item instead of the vanilla drop.
- **Ticks.** The host indexes live custom block entities by type and by a stable per-position phase (`phase(pos, interval)`), so a tick visits only the entities due on it and equal-interval entities spread over their interval. Due entities go to their mod in one `tick` call per (mod, world); the mod hands back only the states it changed. Oversized states are discarded. State saved under another layout version is not handed to the mod (fail closed).
- **Interaction, place and break.** Right-clicking a custom block cancels the stand-in's own interaction and calls `use_block`; the returned message goes to the action bar. After a placed stand-in is tagged, `place_block` may replace the initial state; before removal, `break_block` gets the final state. There is no player for console placements.
- **Menus.** `show_menu` sends a vanilla multi-action dialog. A click arrives as a `DialogClickActionEvent`; the host passes it to every mod's `menu_click` and each acts only on its own action ids.
- **Lazy custom data.** Pumpkin loads a block entity's custom data only when the entity is woken, so the host wakes it (`get_block_entity`) before reading a block's identity.
- **Discovery.** Every 20 ticks the index is rebuilt from the custom data of live block entities, which also picks up chunks loaded since.

## Testing

`scripts/scenario.ps1` starts the server, drives it from the console and from `moddedmc-bot`, and checks log lines. Console-only host commands `moddedmc place|dump` place content and print saved state. `tests/scenarios/m1-counter.txt` and `m2-wayshrine.txt` are the M1 and M2 acceptance tests; `tests/oracle/sethome.txt` runs the same Fabric scenario on a real Fabric server and on ours. The bot can also press dialog buttons (`click <action-id>`) and prints dialogs it receives.

## Known limits

- Mods are trusted code with full access to the process. There is no sandbox and no permission prompt.
- The ABI covers the operations current mods use. A new mechanic may need a server release with a new engine hook or interface. See [INTERFACES-PLAN.md](INTERFACES-PLAN.md).
- `.jar` conversion needs the converter toolchain on the server machine (JDK, Gradle, clang, cargo; Windows PowerShell script) and takes minutes on the first start with a new jar.
- `pack-mod.ps1` packs only the library for the machine it runs on; other platforms are added to the zip by hand for now.
- Libraries are never unloaded, so mods cannot be hot-reloaded.
- Stand-ins must have a block entity; blocks without one need an engine-side identity store.
- The stand-in API keeps its original appearance. The real content path requires the generated pack, and its stock-client hit outline follows the carrier.
- Discovery is O(custom blocks) once a second.
