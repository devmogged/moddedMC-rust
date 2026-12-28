# Attribution and adaptation notice

This crate is a native Rust adaptation of Quark 1.21.1 by Vazkii and the Quark
contributors. The Monster Box, stone clusters, underground styles, Nether
obsidian spikes, Ashen and Trumpet trees, fallen logs, fairy rings, Toretoises, Stonelings,
crabs, the Forgotten and their data use
[4.1-490](https://modrinth.com/mod/quark/version/EAcIW3dC).
Earlier ports use 4.1-489, available at
https://github.com/VazkiiMods/Quark/tree/release-4.1-489%2B1.21.1 and the original project at
https://github.com/VazkiiMods/Quark.

The `CompressedBlocksModule` behavior and the recipe, loot-table, and mineable-tag data in this
crate are derived from that release. The Rust registration and placement implementation has been
adapted for the moddedMC native mod ABI. The Toretoise, Stoneling, crab and Forgotten rigs and animations are
adapted from the released models and their layers. Textures and sounds come from a local Quark jar.

Parrot Egg behavior follows the same 4.1-490 release. The packaged
compatibility icons tint the stock client's own egg model and do not include
Quark's original Egg art. A permitted, isolated original-art AssetPack may
replace the five `moddedmc/item_definitions/egg_parrot_*.json` descriptors
with their exact-model bindings via `pack-mod.ps1 -ReplaceItemDefinitions`.
Keep the original-art package private unless distribution has been cleared.

The common biome tags and vanilla entries in the common stone tag follow
[NeoForge 21.1.217](https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.217/).
The noise shapes, source placement and biome checks follow
[Zeta 1.1-41](https://modrinth.com/mod/zeta/version/K1ud4eOu).

The native Backpack-only binding of Quark 4.1-490's `quark:dye_item` translates
Zeta 1.1-41's dyeable registration and color mix through the 26.4.1 ordinary dye
recipe. The existing additive water-cauldron item tag supplies the matching
dyed-item wash route. This recipe is a native resource adaptation, not a
copied original recipe or a claim about the separate dyeable Item Frame module.

The enabled Variant Ladders / Enhanced Ladders survival group and one-tick
support-loss behavior follow Quark 4.1-490. The block ladder tag is retained
from that release's conditional Variant Ladders datapack; the two native
opt-in aliases select its existing engine placement and scheduling route.

This adaptation is licensed under Creative Commons Attribution-NonCommercial-ShareAlike 3.0
Unported. The complete license text is in `LICENSE.md`.
