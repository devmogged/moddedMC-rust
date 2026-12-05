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
- Shared stationary liquid-burner fluid capability, heat and deposit-only Mechanical Arm integration; original legacy fuel-tag lookup and returned containers.
- Native seed oil and bioethanol world fluids, bucket/dispenser placement and collection, release flow parameters and saved levels. The approved W1 logical-state budget is 410; client carrier capacity is unchanged.

## Evidence and blockers

The full Create and Additions packages now run together. The release ledger records the individual artifact hashes, fresh/restart scenario logs and limitations. Seed oil and bioethanol world-fluid slices use 410 logical block states under the owner-approved W1 budget. This is not the same as the client carrier budget. The fluid PR records its native restart/flow scenario and isolated 26.3 client results; current-main revalidation remains pending.

The full release is not accepted. Native seed oil registration uses the shared #406 interface; full world-fluid parity and graphical acceptance remain outstanding. Other shared dependencies and checks (dynamic comparator output #349, exact support geometry #389, generic goggles providers #563, contraption transforms #606, potato cannon projectile data #617, unloaded saved-chunk snapshots #626, train schedule conditions #630, particle packet assertions #923, client mesh/animation support #926 and itemless block registration #1042) are tracked in the release ledger and #67. The previously blocked wrench spool exchange and accumulator Display Board are now verified by fresh/restart scenarios. Client rendering, Java oracle comparisons and complete BUJA coexistence remain outstanding. Do not close #67 until the release ledger's acceptance requirements pass.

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
integration. The 53 released common keys are represented; the released
ClientConfig and ServerConfig classes are empty. The current native data
payload retains 136 of 154 recipe paths, all 62 tag paths, all 20 block loot
paths and 25 of 26 recipe advancements. The omitted recipes are 17 optional
compatibility definitions (Immersive Engineering, JEED, Mekanism and
Tinkers' Construct) and the ComputerCraft-gated Digital Adapter recipe;
the omitted advancement is its matching acquisition criterion. Counts are
file coverage, not proof of live execution or exact conversion.

Create is a required dependency. On the coordinated Windows workspace, set the isolated `CARGO_TARGET_DIR` and run Cargo and packaging builds through the shared `.wt/build.ps1` gate using an explicit `-Rest` argument array; do not use an unconstrained Cargo invocation. The checked-in normal packer still forces release mode, contrary to the current no-release build rule. Use a gated dev build and the fixture packaging helper with `-Profile dev -SkipBuild -FixtureOnly -WithAdditions -AdditionsAssets cache/createaddition-1.7.2.jar` until the standard packer is corrected. Original art, local references and generated packages are not committed.
