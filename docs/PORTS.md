# Rust mod ports

Every port ships as a `.mmc` in the server's `mods/` folder. Follow the [world safety rules](MOD-ABI.md#for-server-owners) when removing a mod.

## Build a port

Check the **latest release** across loaders and Minecraft versions with `python scripts/port-progress.py --check-releases <crate>` on Modrinth or check CurseForge directly. Verify ambiguous pins by release ID. Use only that release’s behavior, data and permitted assets. Record its version in the crate’s `description`.

The progress chart uses a release-pinned, SHA-256 checked registry ID catalog
when one is configured in `scripts/port-registry-catalogs.json`. The catalog's
public source/previous catalog provenance and exact Modrinth build ID travel
with the measurement; no original JAR is needed for that catalog. For other
ports, English labels/resource metadata are explicitly an estimate (or
recipe-file IDs for recipe-only ports), not an authoritative registry list.
The scheduled Pages build is cache-only: it never acquires an original archive.
A preexisting cached JAR is used only when its build pin resolves uniquely and
its SHA-512 matches the published file metadata. Missing/ambiguous pins,
unavailable metadata or absent/mismatched cache bytes are reported as
unmeasured, never as zero content or a completed bar. The aggregate shows the
measured-port subset. Local measurement also refuses missing/ambiguous pins.
Native source-name matches are not evidence of live registration or behavior.
Do not add fake IDs to satisfy stale translation labels. Historical private
counts retain their historical measurement basis until an authorized
`--private` refresh; an available catalog does not silently recalculate them.

[Plan and test a port](PORT-IMPORT.md) or use `scripts/new-mod.ps1 -Id <id>`. Run `tests/scenarios/<id>.txt` on a fresh server. See [Create](../mods/create), [Chunky](../mods/chunky), the [SDK](../api) and [ABI](MOD-ABI.md).

1. Require the named interface versions the port uses in `Mod::start`. A server that lacks a required version logs its name and skips the mod before worlds load.
2. Keep mechanics in the mod. Create owns its kinetic networks, and each boss or dragon mod owns its AI. The host exposes operations the engine can perform safely. Plan new operations in [INTERFACES-PLAN.md](INTERFACES-PLAN.md).
3. Copy the data from the latest release’s jar into `mods/<id>/resources/data/` unchanged: its own `data/<namespace>/`, plus the vanilla tag files it ships (`data/minecraft/tags/block/mineable/*.json` sets which tool mines each block). Mods whose latest release is older than 1.21 use plural folder names (`recipes`, `loot_tables`, `tags/blocks`); those load too. Recipes that use loader convention tags (`#c:dusts/redstone`) need those tags in `data/c/tags/`, since no vanilla server defines them. Tag entries for blocks and items the port doesn’t register yet are skipped; leave out recipes that need them. A block’s drops come from `<namespace>:blocks/<path>`, as in vanilla.
4. Build with `scripts/pack-mod.ps1 -Crate <name>` or put the crate's path in a [pack manifest](PACKS.md). A pack can also use a prebuilt `.mmc`.

## Where each part of a Java mod goes

Read the original's source next to this table. Keep its ids, block state property names and NBT field names, so saved data and the harness line up on both sides.

| In the Forge or Fabric mod | In the port |
| --- | --- |
| Blocks from a `DeferredRegister` or `Registry.register` | `content.add_block` in `Mod::register`. List every state with its exact property string, such as `axis=x,waterlogged=false`. `physical` names the vanilla block whose hardness, sounds and collision the state uses; `shape` overrides the collision and outline boxes. |
| The block's item | Registered with the block. `item_model` names its model. |
| Items without a block (ingots, alloys, tools) | `items.add_item`. `carrier` names the vanilla item whose stack size, food and tool components it copies. |
| Blockstate JSON and block models | `model` per state, with `x` and `y` rotation as in the blockstate file. Parts that spin go in `rotating_model`, driven by `World::rotate`. |
| Models and textures | Free to redistribute: copy `assets/<namespace>/` into `resources/assets/`. Not free (Create's are All Rights Reserved): leave them out, and the server reads them from a local copy of the original jar. |
| `getStateForPlacement` | The placement hook passed to `add_block`. It gets the clicked face, look direction and sneak state. |
| Block entity class and its `saveAdditional`/`load` | The `entity` id on the block, plus `World::entity` and `World::set_entity`, which copy the block entity's NBT. Keep the original field names. |
| `tick`, `neighborChanged`, `onPlace`, `onRemove` | `content.on_tick`. It runs once per dimension per tick with the queued state, neighbor and chunk load or unload events. |
| `level.setBlock` and reads | Batched `read` and `write` on `World`, which never load chunks. Each write picks its neighbor and client updates. |
| Recipes, loot tables and tags | Copy `data/` unchanged (step 3 above). |
| Brigadier commands | `moddedmc:commands`. |
| Server stopping and save hooks | `moddedmc:lifecycle`. |
| Client-only code (renderers, screens, key binds) | The [companion](COMPANION.md) reads server-supplied definitions and assets. |
| Entities, menus, worldgen, recipes, packets | See the [interface index](MOD-ABI.md#interface-index). |

A new mechanic may need a server release that adds a generic engine hook and a named interface. Existing mods use the versions they were built against. This model gives up direct engine access and cross-mod compiler optimization.

The server's `pack` profile is optimized and incremental for local work. Use `release` with fat LTO for deployment. Each mod builds independently of the server.

## Measure against the original

Use the Java mod with the same seed and settings. Record throughput, MSPT and peak RSS where they apply. Ports should aim for several times the throughput and a fraction of the RAM, with outcomes checked against the original mod. Run `scripts/pregen-bench.ps1 -Radius 1000 -Runs 3` for Chunky. Results are in [BACKLOG.md](BACKLOG.md).
