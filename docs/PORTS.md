# Rust mod ports

Every port ships as a `.mmc` in the server's `mods/` folder. Follow the [world safety rules](MOD-ABI.md#for-server-owners) when removing a mod.

## Import a release and exercise its recipes

Use Python 3.11 or newer. Point the importer at a local release you have verified. It never loads Java classes, copies art or writes to the port by default. Check redistribution rights before committing any data. Keep the JAR and reports under ignored `cache/`.

```sh
python scripts/port_jar.py cache/new.jar --port mods/demo
python scripts/port_jar.py cache/new.jar --against cache/old.jar --port mods/demo --json
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --check
python scripts/port_jar.py cache/new.jar --port mods/demo --select "demo/recipe/*" --craft cache/demo.txt
```

- `--json` lists every changed entry, including classes, mixin configs and nested JARs. Compare source hashes and review those changes before updating a pin. Changes to a dependency, a base game or a loader can affect unchanged code. A data match says nothing about Java behavior.
- `--select` matches below `data/` using singular directory names. Repeat it to include more paths. With `--against`, only added, changed and retired entries are selected. JSON whitespace, key order and old plural directories do not create work.
- Add `--write` to a reviewed selection to import recipes, tags or loot tables. Add `--init` for a new Rust crate that loads just the data. Record the release in its Cargo description and declare dependencies as usual. To accept a custom recipe serializer that the port already handles, pass e.g. `--recipe-type create:milling`. Review every ingredient, output, loader condition and special loot function against the runtime.
- For an update, `--against` supplies the original base. The importer updates only clean copies. A local edit, omission, retired file or unsupported selection blocks the batch before writing. It never deletes a port file. Resolve these separately or narrow the selection. Use `--check` to require matches against the 26.3 target. The `converted` list identifies legacy crafting ingredients translated from `minecraft:chain` to `minecraft:iron_chain`.
- `--craft` writes a new [scenario](../scripts/scenario.ps1) for vanilla shaped and shapeless recipes. Run it on a fresh server with your built packages. Add `--mod create` for a dependency. It supplies inputs, clicks a real table in Survival and verifies the server's item ID, destination and count. It tries one example per tag, using the port and engine data. Override a choice with `--ingredient minecraft:planks=minecraft:oak_planks`. Explicit `--partial` allows a mixed selection and lists skipped recipes in `--json`. For a port such as Quark that filters its own resources at boot, pass `--filtered-pack` with the matching `mods/.cache/*-filtered-v1-*` directory. This tests the recipes retained by that configuration. It cannot prove whether a module should be enabled. Cover remaining variants, disabled recipes, machines, remainders and components separately.

## Build a port

Check the **latest release** across loaders and Minecraft versions with `python scripts/port-progress.py --check-releases <crate>` on Modrinth or check CurseForge directly. Verify ambiguous pins by release ID. Use only that release’s behavior, data and permitted assets. Record its version in the crate’s `description`.

`scripts/new-mod.ps1 -Id <id>` creates `mods/<id>` with one block, model, texture, recipe, loot table and tool tag. Run `tests/scenarios/<id>.txt` on a fresh server. See [Create](../mods/create), [Chunky](../mods/chunky), the [SDK](../api) and its [C tables](MOD-ABI.md).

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
