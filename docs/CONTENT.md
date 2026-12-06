# Content model (design for v1)

This is how mods add blocks, items, entities and the rest so that Create, Saints Dragons and Cataclysm can be ported faithfully. The host supports first-class blocks, items and block entities alongside the legacy M1/M2 stand-in API. Engine work lands in `devmogged/mmc-engine`. All [ports](PORTS.md) get access through named, versioned interfaces.

## Principles

1. **Modded content is first-class in the engine.** A Create shaft is a real block with real block states in the chunk palette, not a barrel with a tag. Ticking, collision, light, redstone, drops and saving all go through the same code as vanilla blocks.
2. **One server truth, two client views.** The server keeps the real ids. Each connection gets a view of it:
   - **Vanilla wire view** (the current representation used by companion clients): every modded block state, item and entity is mapped to something vanilla can show. A block state becomes an unused vanilla state retextured by the pack's resource pack (note block, mushroom block and tripwire states and the like, the way Polymer does it), or a carrier block plus display entities for complex models. Items get custom item models. Entities become display or vanilla carrier entities.
   - **Companion view**: the companion registers a fixed pool of generic blocks, items and entity types at client start. At join, the server sends definitions (model, shape, collision, light, sounds) for the pool slots this pack uses, and then sends modded ids directly. Nothing about the pack is compiled into the companion.
3. **Ids are append-only and saved per world.** Modded registry entries get ids after vanilla's, and the world stores the namespaced-id-to-number map (`moddedmc/registry.dat`). Adding a mod appends; removing one leaves a hole that loading code clears (Forge behavior). The same applies to the network: each connection gets its own id table at configuration time.
4. **Behavior is Rust, data is data.** Block properties, shapes, recipes, loot tables, tags, sounds and models are data, ideally the mod's own JSON from its source or jar, loaded through the same paths as vanilla datapacks. Behavior (kinetics, contraption assembly, AI) is Rust code behind traits shaped like vanilla's (`BlockBehaviour`, `ItemBehaviour`, entity tick, `Goal`).
5. **Keep the original mod's names.** Ids, NBT field names, units and block state property names match the original mod. The harness can then probe the same fields on both sides, and Java worlds can later be imported.

## Registries in v1

Blocks and block states, items, block entities, entity types, menus (container GUIs), recipe types and serializers, loot functions and conditions, sounds, particles, creative tabs, commands and data components. Worldgen (biomes, features, structures) comes through datapacks; see E2 in the backlog.

## Engine work this needs (devmogged/mmc-engine)

- A dynamic block-state registry after the generated vanilla one, with state ids above vanilla's maximum. `BlockStateId` uses a `u32` runtime ID, while generated vanilla indices and client wire carriers remain narrow. See [runtime state capacity](STATE-IDS.md) for the survey, compatibility rules and validation evidence. Registration happens at startup before any world loads. Definitions are leaked to `'static` and frozen, so `&'static Block` and `&'static BlockState` keep working everywhere: an id below the vanilla count reads the generated array, and anything above it reads the frozen modded table.
- Per-connection id translation on every outgoing packet that carries block states, items or entity types (chunks, block updates, inventories, entity spawns and metadata), plus incoming translation for item use and clicks.
- Resource pack generation and delivery, with hashes, for the vanilla view.
- A companion handshake (custom payload channel) that switches a connection to the companion view.
- The trait hooks that vanilla's block, item and entity code already uses, exposed to mods as stable C tables with callbacks for the relevant engine operations.

## Order

1. Dynamic block registry, per-world id map, vanilla-view translation, generated resource pack. The test is a Create shaft rendered from a retextured vanilla state.
2. Items and block entities on the same path.
3. Entities, display-entity rigs and animated models (GeckoLib format, for Saints Dragons and Cataclysm).
4. Companion view.


## Java vanilla view

The host freezes custom definitions before the root world opens and stores the append-only raw id map under `world/moddedmc/registry.dat` (using the configured level folder name). Unregistered saved state ids resolve to air. Anvil chunks save names and properties. Pumpkin chunks use the persisted numeric ids.

The current Java connections all use the same vanilla view. The host reserves powered note block states for static block models or invisible carriers with tracked item displays. As those slots fill, it uses powered target states and intermediate honey levels in bee nests and beehives. Opaque full-block models without a mod-specific block entity can also use dry leaf states with distance 1 through 6. Ordinary dry leaves sent in a reserved state keep their species and persistence, and use distance 7 on the wire. Wet leaf states keep their vanilla mapping. A vanilla note block that occupies a reserved slot is sent as the unpowered variant with the same note and instrument. A vanilla target with a reserved power value is drawn as an idle target. Bee nests and beehives with a reserved level are drawn with the same facing and the empty model. The server keeps their actual power or honey level. Custom items use a paper base plus an item-model component. The server keeps the actual item in inventory and uses its own state when processing clicks and item use. An incoming creative stack with a registered model and the matching carrier is restored to the actual item. Chunk palettes and block updates translate at their wire boundaries.

Content slabs use the six combinations of `type` and `waterlogged` from one vanilla physical slab template. They inherit vanilla placement and water tick scheduling. The stock view first reuses waxed copper slab states and models already assigned to dry full cubes. When those slab slots are full, the matching petrified oak slab state provides collision and shows an item display of the released model. Vanilla waxed copper and petrified oak slabs sent through occupied slots keep their original shape and texture through the matching unwaxed copper or oak slab. The slab display uses a one-block culling box and sends its model in the initial tracking metadata.

Mods can list transient item display parts in `assets/<namespace>/moddedmc/display_parts.json`. Each key becomes `<namespace>:moddedmc/parts/<key>`. A string refers to a block or item model that the host adds to the pack. An object with a `model` field supplies a complete Java item definition. Its references can use vanilla assets or files included elsewhere in the resource pack.

Mods can add a gliding equipment icon with
`assets/<namespace>/moddedmc/gliding_indicator.json`. Set `texture` to a
same-namespace PNG path under `textures/gui/`, `origin` to its upper-left pixel
coordinates and `atlas_size` to the full PNG width and height. The host ships
the definition and atlas together. The companion draws the 9-by-9 icon beside
the armor bar while the chest item can glide.

Registered standalone items may explicitly ship an item definition at
`assets/<namespace>/moddedmc/item_definitions/<item-path>.json`. The host publishes it
as `assets/<namespace>/items/<item-path>.json` under the registered item key.
For example, a wearable with a different head and inventory model:

```json
{
  "model": {
    "type": "minecraft:select",
    "property": "minecraft:display_context",
    "cases": [
      {"when": "head", "model": {"type": "minecraft:model", "model": "example:block/hat"}}
    ],
    "fallback": {"type": "minecraft:model", "model": "example:item/hat"}
  }
}
```

The supported subset includes model leaves with an optional dye tint,
display-context and charged-projectile selects, using-item and
custom-model-data flag conditions, and elapsed-use ranges. Selectors have
distinct cases and a fallback. Models use fully qualified IDs. A definition
may have at most 16 KiB, 64 nodes and nesting depth 8. The host resolves every
branch's model and its parent and texture dependencies
using shipped assets first, then local release jars. Unsupported or malformed
definitions, or missing leaf models, fall back to the registration's model.
Only explicitly shipped overrides for registered standalone items are read;
release-jar item definitions are not automatically imported. This changes only
presentation, never the server's registered identity, defaults or stack components.

Mods can list merged models in `assets/<namespace>/moddedmc/model_merges.json`. Each key is a model path in the mod's namespace and its value lists up to 16 block models. Use a model identifier for an unchanged part or an object with `model` and `face` to orient unrotated cuboids that have only a south face. The host copies their cuboid elements into one generated model and keeps each part's texture aliases independent. Parts come from the mod's assets or its local release jar. The generated model can be used for a carrier block or an item display.

The [companion handshake](COMPANION.md) is required when mods are loaded and currently negotiates hashed asset delivery. It loads the same resource definitions from its cache while these vanilla-view mappings remain in use.

Pack generation copies the referenced model and texture dependencies from local jars. The generated ZIP is required when real content is present and takes the Java pack offer. The stock outline follows the carrier. Server-side collision and outline queries use the registered shapes.
