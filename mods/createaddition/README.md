# Create Crafts & Additions (partial)

Native Rust port of **Create Crafts & Additions 1.7.2** (NeoForge Minecraft 1.21.1), by MRH (MIT). See [release inventory](../../docs/ws/createaddition-1.7.2.md) and issue #67 for the remaining acceptance requirements.

## Implemented source slices

- Independent Create kinetic service (merged PR #73), including signed generator and consumer speeds, stress, lifecycle and saved state.
- Stationary electric motor, alternator, creative FE source and rolling mill, with native tick and inventory interactions and guarded block-entity writes.
- Stationary small/light/large connectors, redstone relay and five spool items. Reciprocal wire graph, per-dimension persistence, unloaded-path connectivity, split/merge, two-buffer network and local machine energy transfer.
- Modular accumulator controller-owned storage and bounded formation/splitting; pending split records and guarded multi-entity writes (not crash-atomic).
- Capacitor item and source custom-data FE logic; stationary Tesla FE storage and redstone discharge. Tesla armour protection is currently limited to players; shocking effects and belt charging are not implemented.
- Original passive materials, native 6400-tick biomass pellet fuel, additional crafting/rolling/processing recipes, loot tables and relevant tags from the published release. Mechanical crafting recipe payloads are included; execution parity is not established.

## Evidence and blockers

The independent kinetic service and base Create fresh/restart scenarios passed before this gameplay milestone. The current Additions crate passed 39 unit tests and strict Clippy; Create passed 194 tests, including a regression for late restored add-on stress reconciliation. Dev DLL builds passed through the machine-wide gate. The singleton placement dispatcher correction allowed both DLLs to register on the shared host; the full package then failed world startup with `custom block carrier slots exhausted`. A reduced, uncommitted diagnostic Create package retaining the actual kinetic provider demonstrated motor signed speeds, overload/recovery, redstone, alternator production, rolling two copper ingots into four rods, saved output, spool inventory accounting and reciprocal wire persistence. It exposed restart stress and reversed connector placement defects, now corrected in code; post-fix live acceptance is still pending. The accumulator scenario is not yet live-verified. This is not full-package or original-client parity. The current registered gameplay slice uses 248 block states within the W1 budget of 400; this is not the same as the stock-client carrier budget.

The full release is not implemented. Shared generic FE, fluid, belt processing, contraption and custom-effect/equipment support remain necessary. Other outstanding work includes wire rendering and contraption transforms, connector inter-mod capability parity, accumulator multi-placement/comparator/connected textures, original scroll/wrench interaction, pump, servo, portable energy interface, digital adapter, both fluids, liquid burner, remaining food/tools/fuel, charging recipes and Java oracle comparisons. Do not close #67 until these and all live acceptance requirements pass.

## Packaging

Machine settings are read once at startup from
`config/createaddition/createaddition-common.toml`. The file is created from
`common-defaults.toml` when absent. It uses the released 1.7.2 section/key
names for motor, servo, pump, alternator and rolling mill energy, speed,
stress and duration, Tesla transfer/charging/discharge, capacitor capacity and
rate, amulet effects/rate, diamond-grit sandpaper durability and barbed-wire
damage. The audio switch controls server-emitted Tesla/amulet sounds; original
client-only machine ambience is not implemented. Invalid individual values
fall back to release defaults. Restart after editing. Wire, accumulator,
portable interface, liquid burner and conditional compatibility settings
remain separate work.

Create is a required dependency. On the coordinated Windows workspace, set the isolated `CARGO_TARGET_DIR` and run Cargo and packaging builds through the shared `.wt/build.ps1` gate using an explicit `-Rest` argument array; do not use an unconstrained Cargo invocation. The checked-in normal packer still forces release mode, contrary to the current no-release build rule. Use a gated dev build and the fixture packaging helper with `-Profile dev -SkipBuild -FixtureOnly -WithAdditions -AdditionsAssets cache/createaddition-1.7.2.jar` until the standard packer is corrected. Original art, local references and generated packages are not committed.
