# Create Crafts & Additions (port in progress)

Native Rust port of **Create Crafts & Additions 1.7.2** (NeoForge Minecraft 1.21.1), by MRH (MIT). See [release inventory](../../docs/ws/createaddition-1.7.2.md) and issue #67 for the remaining acceptance requirements.

## Implemented source slices

- Independent Create kinetic service (merged PR #73), including signed generator and consumer speeds, stress, lifecycle and saved state.
- Stationary electric motor, alternator, creative FE source and rolling mill, with native tick and inventory interactions and guarded block-entity writes.
- Stationary small/light/large connectors, redstone relay and five spool items. Reciprocal wire graph, per-dimension persistence, unloaded-path connectivity, split/merge, two-buffer network and local machine energy transfer.
- Modular accumulator controller-owned storage and bounded formation/splitting; pending split records and guarded multi-entity writes (not crash-atomic).
- Capacitor item and source custom-data FE logic; Tesla discharge, charging and sequenced assembly, Shocking effect and electrum amulet.
- Electric pump, servo, portable energy interface, mounted accumulator transfer, liquid burner and internal seed-oil/bioethanol processing.
- Native chocolate and honey cakes, barbed wire damage and slowdown, diamond-grit sandpaper, 6400-tick pellet and 57600-tick biomass block fuel.
- Original materials, crafting, rolling, processing, mechanical crafting and advancement payloads; five accumulator Display Link modes and the digital adapter's empty text source.

## Evidence and blockers

The full Create and Additions packages now run together. The release ledger records the individual artifact hashes, fresh/restart scenario logs and limitations. At the food/movement milestone, 89 Additions tests and the full workspace gate passed. The registered gameplay slice uses 378 block states within the W1 budget of 400; this is not the same as the client carrier budget.

The full release is not accepted. Open dependencies include native fluid and bucket registration (#406), dynamic comparator output (#349), exact support geometry (#389), staged-hand inventory transactions (#273), and external display-board layouts (#71). Moving wire transforms, optional integrations, client rendering and Java oracle comparisons remain outstanding. Do not close #67 until the release ledger's acceptance requirements pass.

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
portable interface and liquid burner settings are also active; the
optional docking compatibility configuration requires its corresponding
integration.

Create is a required dependency. On the coordinated Windows workspace, set the isolated `CARGO_TARGET_DIR` and run Cargo and packaging builds through the shared `.wt/build.ps1` gate using an explicit `-Rest` argument array; do not use an unconstrained Cargo invocation. The checked-in normal packer still forces release mode, contrary to the current no-release build rule. Use a gated dev build and the fixture packaging helper with `-Profile dev -SkipBuild -FixtureOnly -WithAdditions -AdditionsAssets cache/createaddition-1.7.2.jar` until the standard packer is corrected. Original art, local references and generated packages are not committed.
