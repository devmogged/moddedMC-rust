# Create Recycle Everything 1.0.2

Native drop-in port of the Forge 1.20.1 release. The reference artifact is
`create_recycle_1.0.2_forge_1.20.1.jar`, CurseForge file 4714469, SHA-1
`e388ad4db938eaeddcaac49b49d5997794a3cfc8`. The three item constructors
declare common rarity, a maximum stack size of 64, and no behavior overrides.
Their native item IDs are unchanged.

The released 162 crushing recipes, three shapeless reassembly recipes and 45
item tags are represented as 26.3-compatible data. The port uses Create's
existing crushing-wheel machinery, and vanilla crafting for reassembly.
Recipe times, chances, counts and source identifiers are preserved, except for
26.3 identifier/schema changes: `chain` becomes `iron_chain`, `scute`
becomes `turtle_scute`, and the retired music-discs tag is replaced with a
local tag containing the 1.20.1 discs. No original code or textures are shipped.

Pack as `create-recycle.mmc` with the dependency `create`. Install both
packages and provide the exact released jar through `MODDEDMC_ASSET_JARS`
for its item models and textures, just as for Create.

Acceptance tracking: #1211. The crushing and reassembly scenarios exercise
the three materials, a nested wood tag, actual crafting and restart persistence.
The real-client scenario checks the three names and stack counts, all three
crafting outputs, and captures their inventory presentation. Base Create's
global render diagnostics remain tracked by #1173: a Create-only control
reproduced the same 53 distinct missing-texture warnings as the combined pack.
