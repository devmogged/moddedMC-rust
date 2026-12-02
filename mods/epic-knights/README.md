# Epic Knights 10.18

Rust port of the 26.3 release, using registry identifiers and numeric gameplay
facts from the upstream 26.3 branch at
`3fa61e22ee6b962861b34cdcf443239d01f9f5e6`. Registry identifiers remain
`magistuarmory:...`; the native mod crate is `epic-knights`.

## Local resources

Epic Knights is All Rights Reserved. No upstream code, textures, or original
JSON files are committed. Before packing for local use, prepare the supported
recipes, loot tables and tags from the exact NeoForge 26.3 10.18 jar:

```powershell
python mods/epic-knights/prepare-resources.py "X:\T3 Projects\mcmod-rust\cache\epic-knights-10.18\epic-knights-26.3-neoforge-10.18.jar"
```

The script validates SHA-1, selects only supported JSON formats, rejects
unregistered item references, and adds vanilla equivalents for common material
tags. Output is ignored by Git. Pack only for authorized local use. The
coordinator owns packaging and live scenario execution.

## Coverage and limitations

- Registered weapon and shield variants for all eleven material tiers, special
  melee weapons, armor pieces, bows, crossbows, horse armor, and crafting
  materials. Melee damage, attack speed, reach, durability, repair tags and
  enchantability follow source defaults. Armor uses per-slot source defense,
  toughness, knockback resistance and durability.
- Vanilla carriers provide the baseline shield/armor/weapon behavior and
  visuals. Heavy shields refresh Slowness I in a player's held slots according
  to the source weight threshold; equipped jousting pieces refresh Slowness II.
  Shield tooltips report release weight and block limit, including fractional
  material bonuses. The block limit is informational until overflow is wired.
  Dyeable armor retains its release default color component. Standalone
  decorations have their original IDs and one-item stack limits, with standard
  crafting recipes imported when available. Decoration rendering is pending.
  Two-handed weapon penalties update the saved attribute component on player
  inventory weapon stacks when offhand occupancy changes. Guarded slot edits
  preserve unrelated stack components and reject a concurrent offhand swap.
  Native equipment synchronization applies the changed damage/speed and
  exposes them in stock attribute tooltips. Release-specific warning text,
  live multiplayer verification remains pending. Nonplayer living entities
  update equipped weapon penalties from the actual offhand snapshot and
  refresh heavy-shield and jousting slowness in their correct slots.
  Custom shield damage overflow, sword blocking,
  armor piercing, silver undead damage, flame laceration, halberd
  dismount, lance charge and ranged draw/velocity behavior require additional
  generic combat and held-stack APIs. They are not represented as completed.
- Imported standard shaped, blasting and smithing transform recipes are available
  as local datapack resources. Tag ingredients use the object format accepted by
  Pumpkin's dynamic recipe loader. Dye recipes accept one target and multiple dyes, preserving saved components.
  The local importer also generates a native-module-scoped heraldry recipe:
  a crafting finisher transfers the banner base color and layers onto eligible
  shields, chestplates and horse armor while retaining other saved components.
  The stock recipe-book entry uses a representative shield; live crafting
  and rendering still need coordinator verification. Decoration attachment
  stores source slot-compatible entries, opaque tint and same-kind replacement
  in namespaced custom data without discarding existing armor components.
  Dyeable standalone decorations expose their release default tints, and the
  first attachment adds a stock-client-visible decorated name without stacking
  the prefix on subsequent attachments. Removal returns the banner, reverse
  decoration order and stripped armor in a native container component on a
  single-use medieval bag. Opening atomically replaces the bag with all its
  contents in the same player inventory. If they do not fit, the bag remains
  intact; release-style overflow drops require durable world transfer. Client
  rendering and live verification remain pending; no custom blocks are added.
- The eight source loot tables are appended to their matching vanilla chests
  through native nested evaluation (same seeded random stream, weighted
  alternatives and variable rolls). The local resource preparation above
  remains required; no original loot JSON is committed. Coordinator must
  verify active datapacks and runtime loot.
- Fresh zombies, skeletons, piglin brutes, zombified piglins and wither
  skeletons receive release-default equipment pools after native equipment
  generation. Loaded mobs are not rerolled. Defaults are hard-only, 50%
  per-slot (half for shields), with the source 30% wither-skeleton override.
  Optional `mob-equipment.json` in the mod data directory accepts
  `equipMonsters`, `equipMonstersOnlyIfHard`, `equipChance`,
  `overrideEquipment`, and `groups`. Each group specifies `mobs`,
  optional `dimensions`, optional `chance`, and six `slots` lists (main
  hand, feet, legs, chest, head, offhand). Restart to reload settings.
- Imported banner pattern items use the native loom pattern carrier. The
  startup registry snapshot resolves custom pattern tags, synchronizes them
  to 26.3 Java clients and encodes banner layers using real registry IDs.
  Banner registry/tag changes require a restart; licensed pattern textures
  and live client verification remain pending.

Live verification is delegated to the coordinator via
`tests/scenarios/w1-epic-knights.txt` and
`tests/scenarios/w1-epic-knights-smithing.txt`.
