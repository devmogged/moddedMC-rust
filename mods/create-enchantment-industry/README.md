# Create: Enchantment Industry (partial)

Native Rust port in progress from the published **2.5.4 Fabric beta** for **Minecraft 1.20.1**, by DragonsPlus (LGPL-3.0-or-later). The currently available `2.5.4b` NeoForge source checkout uses the same original registry IDs; the exact 2.5.4 Fabric binary was inspected with `javap` for the plain item entries.

## Working passive content

`create-enchantment-industry.mmc` registers `create_enchantment_industry:blazes_enchanting_handbook` and `create_enchantment_industry:experience_cake_base` as ordinary stackable items. The source defines both using `Item::new`, with no in-air or block-use processing behavior. The released material, beacon-base, pickaxe, belt-upright and fan catalyst tags are shipped using the current singular registry directory names, including optional references to uninstalled integrations. Tags requiring native world-fluid registration remain pending.

Build: `powershell -NoProfile -File scripts/pack-mod.ps1 -Crate create-enchantment-industry`.

The published release's original models and textures are loaded from the locally provided jar via `MODDEDMC_ASSET_JARS` and **not committed**. The original LGPL license text is bundled in `LICENSE.md` and inside the `.mmc`.

Verification: `cargo test -p create-enchantment-industry` (1/1), `cargo fmt --package create-enchantment-industry -- --check`, `cargo clippy -p create-enchantment-industry --all-targets -- -D warnings`, and `tests/scenarios/ws4-enchantment-industry-items.txt`. The live scenario confirms both real registry IDs via `/give` and `/clear`, and both item stacks survive restart.

`cei-ordinary-crafting.txt` verifies all five unconditional ordinary crafting recipes with real crafting-table clicks, exact ingredient consumption and a restart after each result. `cei-release-tags.txt` verifies selection of the two super-XP material item tags by Create's Attribute Filter, a functional level-one beacon on super-XP blocks, and smoking through all three Blaze machines with exact output counts retained across restart. The native `/clear #tag` predicate still uses static vanilla item membership (#1086); it is not the tag-consumer oracle.

## Pure experience arithmetic (not yet player-accessible)

`src/experience.rs` ports the **released Fabric 2.5.4 bytecode**, rather than silently using 2.5.4b's later NeoForge implementation. `ExperienceHelper.getExperienceForNextLevel` and `getExperienceForTotalLevel` retain the published i32 XP thresholds and overflow semantics (the newer source uses long arithmetic and clamps). `getExperienceForPlayer` uses Java's positive-infinity-tie rounding. `ExperienceHelper.getExperienceFromFluid`, `getFluidFromExperience` and `CEIFluidUnits` implement the original 81 raw Fabric fluid units per mB, exact multiplications and overflow checking. Six targeted arithmetic tests cover thresholds, high-level overflow, rounding, and unit conversion. They do not grant XP, repair items or transfer live fluid.

## Experience processing milestone

Liquid Experience has its own flowing block and Bucket o' Enchanting. By
default, a player or dispenser releases 1,000 XP when emptying the bucket into
a valid space. To place the liquid instead, set
`{"experienceVaporizeOnPlacement":false}` in
`config/create-enchantment-industry/fluids.json`. An empty bucket can then
recover a source. This option does not change transferring the bucket's
contents into Create storage.

An open Create pipe consumes Liquid Experience at one XP per mB. It awards
XP to a player inside the pipe's effect area or releases experience orbs when
the area is empty. Hatch deposits, hatch withdrawals, and player showers award
their corresponding advancements after the transfer succeeds.
The lantern reads the release's capacity, drain rate, orb pull toggle, radius
and force from `fluids.json`. Create pipes use the same configured capacity.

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

## Classic Blaze Enchanter (Fabric 2.5.4)

The block is registered in all 16 directional heat states, but the release
disables its interactions by default. To enable it, set
`{"classicBlazeEnchanter":true}` in the server's
`config/create-enchantment-industry/classic.json` before startup. The same
file accepts the release's normal/super cost coefficient keys and
`classicBlazeEnchanterSuperEnchantingCurseLevelDroppingRate` and
`classicBlazeEnchanterFluidCapacity` (default 4,000 mB, minimum 1,000 mB).
The configured capacity applies independently to both tanks and is shared by
the block's fuel handling and Create pipe transfers.

Set a filled ordinary or super enchanting template on the ghost filter.
Compatible equipment can enter by hand, direct belt input or Mechanical Arm.
The machine chooses one eligible weighted upgrade per 200-tick operation,
reserves its exact result and cost across saves, and debits the XP on completion.
The input remains unavailable to arms until no eligible upgrades remain.
Its two tanks share the Blaze machines' bottom pipe endpoint.

Ordinary processing, disabled-default behavior, direct belt input, arm
extraction, automatic neighbor and pulling-funnel output, manual fuel,
bottom pipe transfer and covered super processing passed headless scenarios
with restarts. A blocked pulling funnel prevents adjacent export, and a
completed item never ejects into free air. Exposed lightning, the
dependency-gated smithing recipe, advancement, sounds, renderer
and exact client feedback are still outstanding.

## Printer (Fabric 2.5.4)

Engineer's Goggles show the printer's tank and the known cost for enchanted
book and custom name printing. The front slot displays the current template.
The release's `enable*Printing` flags and `printingCustomNameAsItemName`
can be set in `config/create-enchantment-industry/fluids.json`.
The printer plays its start cue once it reserves an operation. A custom
printing recipe can configure its completion sound and pitch range.

Create exposes the printer's existing single 4,000 mB tank on UP and all
four horizontal faces, including the front, but not DOWN. Unsided access
is also supported. Both insertion and extraction use the same tank;
network writes guard the observed entity preimage and preserve the
printer's template and processing state. `cei-printer-pipes.txt` exercises
real pipe transfer, XP book printing (125 mB for Efficiency II + Mending I),
reverse extraction, sided access, capacity and restart persistence.

XP custom-name and enchanted-book printing are implemented. Written-book
copying (10 mB black dye per page), supported Create item copying (10 mB
black dye), one banner pattern (100 mB matching dye), package address
(10 mB black dye) and package pattern (100 mB black dye) have native
transformation tests. Their live acceptance is blocked by #987: Create
Dragons Plus 1.11.9 owns the actual source/flowing dye IDs, dye buckets,
tags and acquisition recipes. CEI does not register or substitute them.
Once registered, test real black dye acquisition and pipe supply, exact
debits, insufficient/wrong fluid rejection and restart for all black-dye
modes; test matching red dye and incorrect color for banner printing.
The release's 250 mB dye custom-name/RGB style mode has a default data-map
transformation and focused test; live registered dye remains unverified. Injecting unregistered fluid IDs
does not establish live acceptance.

Single-item grindstone disenchanting and enchanted-book printing resolve
minimum costs and curse membership from the host's effective enchantment
registry, including datapack changes. The snapshot is cached per datapack
generation and unknown definitions fail closed. The CEI algorithms remain
those of Fabric 2.5.4; the definitions come from the native server's loaded
registry. Custom registry metadata has unit coverage; the live
`cei-effective-enchantments.txt` reload/restart scenario requires a server
containing #642. Blaze selection and forging still use the pinned legacy
metadata table.

Natural lightning charges Create experience blocks, including the support
block opposite a tagged lightning rod's facing. The released random walk
uses three to five branches of one to eight steps, sampling up to ten
neighbor positions per step. Configure the natural-strike probability in
`config/create-enchantment-industry/processing.json` with
`regularLightningStrikeTransformXpBlockChance` (0–1, default 1).
The direct, vertical-rod and horizontal-rod conversions and restart are
covered by `cei-lightning-charge.txt`. The exact level-event particles
are not exposed by the current effects interface; the native port emits
electric sparks instead. Machine-triggered strikes are a separate slice.

The schematic copying transformation preserves the original stack's
components (including owner/file, anchor, rotation, mirror and bounds),
sets count to one and requires `create:empty_schematic` plus 10 mB black
dye. Full live acceptance additionally needs Create's actual filled
`create:schematic` registration and file/upload/placement lifecycle;
only the empty schematic is registered at present. CEI must not invent
the filled item or its ownership contract.

Standalone `create_enchantment_industry:printing` datapack recipes are
supported for ordinary item/tag ingredients, fluid ID/tag, whole-mB
amounts expressed in Fabric droplets (81 per mB), and one component-free
result stack. The ghost template is not consumed. The exact release jar
ships no instances of this recipe type; `cei-printer-recipe.txt` supplies
a synthetic test fixture with real vanilla water. Remaining parity gaps:
legacy SNBT-to-native-components migration and fluid NBT subset matching,
Fabric load conditions, last-recipe priority for overlapping recipes,
fractional-mB quantities. Sequenced
assembly needs a Create provider contract that retains and matches both
ordered item ingredients and the fluid ingredient: `create_assembly` v1
only queries a single input, and `Assembly::parse` accepts external steps
with one ingredient. An authoritative result/advance with commit-safe
preimages is required before consuming a step. Recipe-specific sound
effects need a post-commit event callback; the existing transport offer
is a pure proposal. Unsupported variants fail closed rather than silently
discarding NBT or approximating fluid quantities.

## Missing

The [Fabric 2.5.4 tracking checklist](https://github.com/devmogged/moddedMC-rust/issues/69)
records verified machine behavior and remaining checks. Open work includes
sequenced assembly, optional Apotheosis integrations, and the remaining
client comparisons.
