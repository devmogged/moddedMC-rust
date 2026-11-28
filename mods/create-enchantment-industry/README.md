# Create: Enchantment Industry (partial)

Native Rust port in progress from the published **2.5.4 Fabric beta** for **Minecraft 1.20.1**, by DragonsPlus (LGPL-3.0-or-later). The currently available `2.5.4b` NeoForge source checkout uses the same original registry IDs; the exact 2.5.4 Fabric binary was inspected with `javap` for the plain item entries.

## Working passive content

`create-enchantment-industry.mmc` registers `create_enchantment_industry:blazes_enchanting_handbook` and `create_enchantment_industry:experience_cake_base` as ordinary stackable items. The source defines both using `Item::new`, with no in-air or block-use processing behavior. It also ships only their applicable `create:upright_on_belt` tag, adapted from the Fabric release's plural `data/create/tags/items/upright_on_belt.json`; entries for not-yet-registered items were deliberately excluded.

Build: `powershell -NoProfile -File scripts/pack-mod.ps1 -Crate create-enchantment-industry`.

The published release's original models and textures are loaded from the locally provided jar via `MODDEDMC_ASSET_JARS` and **not committed**. The original LGPL license text is bundled in `LICENSE.md` and inside the `.mmc`.

Verification: `cargo test -p create-enchantment-industry` (1/1), `cargo fmt --package create-enchantment-industry -- --check`, `cargo clippy -p create-enchantment-industry --all-targets -- -D warnings`, and `tests/scenarios/ws4-enchantment-industry-items.txt`. The live scenario confirms both real registry IDs via `/give` and `/clear`, and both item stacks survive restart.

## Pure experience arithmetic (not yet player-accessible)

`src/experience.rs` ports the **released Fabric 2.5.4 bytecode**, rather than silently using 2.5.4b's later NeoForge implementation. `ExperienceHelper.getExperienceForNextLevel` and `getExperienceForTotalLevel` retain the published i32 XP thresholds and overflow semantics (the newer source uses long arithmetic and clamps). `getExperienceForPlayer` uses Java's positive-infinity-tie rounding. `ExperienceHelper.getExperienceFromFluid`, `getFluidFromExperience` and `CEIFluidUnits` implement the original 81 raw Fabric fluid units per mB, exact multiplications and overflow checking. Six targeted arithmetic tests cover thresholds, high-level overflow, rounding, and unit conversion. They do not grant XP, repair items or transfer live fluid.

## Experience processing milestone

The native Create item drain accepts experience bottles, returning an empty
glass bottle and transferring 10 mB of experience per bottle. The basin and
mechanical press compact the released cake-base recipe; a spout consumes
1,000 mB of experience to fill the cake, and a powered saw cuts it into four
slices. Both `cei-experience-bottle.txt` and `cei-cake-processing.txt` passed
on the shared native server, including restart persistence and the 999 mB
insufficient-fluid case. The cake scenario seeds the spout through block
data; this does not establish live collection or world-fluid registration.

Ordinary and super experience nuggets and storage blocks are registered,
with crafting conversions and a native item-use callback that emits three
XP per nugget. Sneaking selects one nugget instead of the entire stack.
The host owns orb subdivision and motion; exact release trajectories and
live nugget pickup still require acceptance testing.

## Missing

This is **not** a complete enchantment-processing port. Blaze enchanters,
printer, mechanical grindstone, world XP fluid, live experience hatch and
lantern, enchanting templates and other contents still depend on
source-matched processing, item components, Create services, fluid handlers
and host callbacks. Full original Fabric 2.5.4 oracle parity and stock-client
visual checks remain outstanding.
