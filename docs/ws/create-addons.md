# WS-4: Create addons (P5)

Branch: `ws/create-addons`. Survey date: 2026-11-20. The target server is Java 26.3; versions below are the **mod's own latest available releases**, even when built for another Minecraft version. Work in a separate `.mmc` crate for each addon. The Create host is provided by `mods/create`, and WS-0 owns the shared ABI and inter-mod services.

## M0: addon inventory and dependencies

| Addon / source | Release checked | MC / loader | Code or distribution license | Java/runtime behavior vs datapack content |
| --- | --- | --- | --- | --- |
| [New Age](https://modrinth.com/mod/create-new-age) ([source](https://gitlab.com/antarcticgardens/create-new-age)) | `1.2.0+mc1.21.1` | 1.21.1 NeoForge | BSD-3-Clause | 178 Java classes, 55 recipe JSON files, 12 tag JSON files. Electric networks, motor, generator coils and energiser are executable behavior; normal recipes and tags are data. |
| [Crafts & Additions](https://modrinth.com/mod/createaddition) ([source](https://github.com/mrh0/createaddition)) | `neoforge-1.21.1-1.7.2` | 1.21.1 NeoForge | MIT | 275 classes, 154 recipes, 62 tags. Alternator, electric motor, rolling mill, connectors and electricity storage need runtime hooks; crafting, crushing and ordinary Create recipes are data. Custom charging and rolling recipe handling require behavior. |
| [Enchantment Industry](https://modrinth.com/mod/create-enchantment-industry) ([source](https://github.com/DragonsPlusMinecraft/CreateEnchantmentIndustry)) | `2.5.4` **beta**, published 2026-11-18; latest stable `1.4.1` | 1.20.1 Fabric (beta); 1.20.1 Forge/NeoForge (stable) | LGPL-3.0-or-later | Latest beta jar: 494 classes, 47 recipes. Experience fluids, enchanters, disenchanting and printing are executable. Mixing/compacting and crafting JSON are data where their ingredients exist. Source checkout currently `2.5.4b` NeoForge; cross-loader differences must be checked against the Fabric 2.5.4 jar before porting. |
| [Central Kitchen](https://modrinth.com/mod/create-central-kitchen) ([source](https://github.com/DragonsPlusMinecraft/CreateCentralKitchen)) | `2.6.2b` | 1.21.1 NeoForge | LGPL-3.0-or-later | 236 classes, 0 recipe JSON files, 3 tags. Farmer's Delight cooking and mechanical-arm integration, packager unpacking and Create deployer/transport mixins. This is primarily integration code, not a recipe-only mod. |
| [Steam 'n' Rails](https://modrinth.com/mod/create-steam-n-rails) ([source](https://github.com/Layers-of-Railways/Railway)) | `1.7.3+forge-mc1.20.1` | 1.20.1 Forge/NeoForge | LGPL-3.0-only | 959 classes, 2,865 recipe JSON files, 430 tag JSON files. Bogeys, train cars, coupling, signals, track features and schedule behavior depend on Create trains. Crafting/stonecutting/processing recipes are data once corresponding items and recipe types exist. Wait for WS-3. |
| [Ultimate Factory](https://modrinth.com/mod/create-ultimate-factory) | `2.2.4` | 26.2 Fabric | All Rights Reserved; no published source link | 31 classes, 37 recipes, 2 tags. Several compacting and crushing recipes are data, but entity event logic is present. Keep source jar locally; no public redistribution of its code/data/assets without permission. |
| [Create More Recipes by iglee42](https://www.curseforge.com/minecraft/mc-mods/create-morerecipes) ([source](https://git-cmr.iglee.fr)) | `1.2.1-fix1` | 1.21.1 NeoForge | MIT | 70 classes, 9 recipes. Ordinary mixing/compacting JSON can become datapack content; block spout, smithing press, snowman cooler, fan heat/cooling and custom recipe types need code. This is **not** the similarly named Modrinth `additional_recipes` mod. |
| [Copper & Zinc](https://modrinth.com/mod/create-copper-zinc) | `2.0.0` | 1.21 / 1.21.1 Forge/NeoForge | All Rights Reserved; no published source link | 2 classes, six JSONs for `create_copper_and_zinc:crushing_*`, `milling_*`, `mixing_*` (asurine and veridium). Mechanics are data-only, but copying the original recipe files to public git is blocked by license. |
| [Create Recycle Everything by NoCube](https://www.curseforge.com/minecraft/mc-mods/create-recycle-everything) | `1.0.2` | 1.20.1 Forge | All Rights Reserved; no published source link | 6 classes, 165 recipe JSON files. Crushing and recycling dominate; three added items are diamond shard, netherite shard and feather fluff. Restricted code/data/assets stay local. It is a different project from Create Recycling and Create Recycle Everything (Continued). |

Version evidence: the Modrinth projects' version lists (latest chronological file and, when applicable, the latest stable) and the two exact CurseForge project pages. Jars were downloaded into the ignored `cache/ws4/` folder, never committed. Counts are archive-entry counts, not a completeness or port-quality metric. The `1.4.1` Enchantment Industry stable jar was also inspected separately (146 classes, 27 recipes).

### Source study and exact hooks

Six published source repositories were checked out separately under `D:/mc-ref/*-latest`. These are current source snapshots rather than independently verified tags corresponding to every listed release. Their revisions are: New Age `57f66eb`; Crafts & Additions `007a0ed`; Enchantment Industry `7cb2e9f` (2.5.4b NeoForge); Central Kitchen `9ba56a9`; Steam 'n' Rails `7441960c`; Create More Recipes branch `1.21.1` `79cc098`. Match method bodies with the correct released jar before implementing gameplay logic.

- **Crafts & Additions:** `com.mrh0.createaddition.blocks.electric_motor.ElectricMotorBlockEntity` extends `GeneratingKineticBlockEntity`. Its `getGeneratedSpeed()` returns zero when inactive and otherwise uses `convertToDirection(motorSpeed, FACING)`; `tick()` checks available energy, consumes energy and calls `updateGeneratedRotation()` on activation changes. `getEnergyConsumptionRate(float)` depends on absolute RPM. `AlternatorBlockEntity.calculateStressApplied()`, `tick()`, `getEnergyProductionRate(int)` translate Create rotation to stored electricity. `RollingMillBlockEntity.tick()`, `process()`, `find(...)` and its item handler need Create processing and recipe access. Follow energy storage NBT in `read`/`writeSafe`.
- **New Age:** `org.antarcticgardens.cna.content.electricity.generation.coil.GeneratorCoilBlockEntity.calculateStressApplied()`, `tick()` and `takeGeneratedEnergy()` use Create speed/stress and electricity. `ElectricalNetwork.addNode()`, `removeConnection()`, `updateConsumersAndSources()`, `insert(..., TransactionContext)`, `destroy()` and `tick()` manage a separate electrical graph. `ElectricalConnectorBlockEntity.setNetwork()` binds the graph to world blocks. `CNARecipeTypes` includes custom energising, requiring its own serializer/processor.
- **Enchantment Industry:** the 2.5.4b source includes `common.processing.enchanter.BlazeEnchanterBlockEntity.tick()`, `updateEnchanterIfLevelReady()`, `insertItem()`, `extractItem()`, `read()` and `write()`; `common.fluids.printer.PrinterBlockEntity.onItemEnters()`, `onItemHeld()`, `tick()`, `read()`, `write()` act on Create transported item stacks and fluids. Check all changed loaders/mixins in the latest 2.5.4 Fabric jar before implementation.
- **Central Kitchen:** `common.packager.RecipeUnpacking` implements layout matching through `aggregate()`, `orderPattern()`, `multiplier()` and `assign()`; `integration.farmersdelight.mechanicalArm.CookingPotArmInteractionPoint` and `CuttingBoardDeployerRecipe` bridge Farmer's Delight inventory/cooking to Create. `mixin.create.BeltHelperMixin`, `mixin.create.client.BlazeBurnerBlockEntityMixin`, and Farmer's Delight cooking pot/skillet integration are not replicated by installing data files.
- **Steam 'n' Rails:** `com.railwayteam.railways.api.bogeymenu.v0.BogeyMenuManager`, railway `RailwaysSequencedAssemblyRecipeGen`, `RailwaysItemApplicationRecipeGen`, and track/bogey code depend on Create's train graph, bogey and schedule internals. Detailed call-chain study is deferred until WS-3 trains expose their interfaces.
- **More Recipes:** the release's [`1.21.1` source branch](https://github.com/iglee42/create-more-recipes/tree/1.21.1) at `79cc098` confirms that `HeatConditionMixin` adds `cooled` and `frozen`, and `BasinRecipeMixin.cmr$checkForCooler` rejects a cooled/frozen recipe without a snowman cooler directly below the basin at the required heat. The cooler's `tick()`, `tryUpdateFuel()` and `applyCreativeFuel()` manage normal, special and creative fuel; these are required for the vanilla-item ice recipes to work. Packaged classes `fr.iglee42.cmr.autosmithing.SmithingPressBlockEntity`, `blockspout.BlockSpoutBlockEntity`, `cooler.SnowmanCoolerBlockEntity` and mixins `AirCurrentMixin`, `BasinRecipeMixin`, `HeatConditionMixin` prove a recipe-only treatment would lose mechanics. Its nine JSONs include `cmr:mixing/blue_ice`, `packed_ice`, `frozen_cake`, `cmr:compacting/frozen_cake` and `cmr:block_spouting/grass_block`.
- **Other archive-only checks:** Ultimate Factory includes `create_ultimate_factory.event.LivingEntityEvents`; Copper & Zinc has only six processing recipes; Recycle has its three shard/fluff item classes plus the crushing data. No source-level behavioral claims are made for the ARR mods.

### Service contract requested from WS-0 M2

**Create inter-mod service first, not server-specific Rust imports.** An addon must request a named, versioned C table from `create.mmc`, then keep its own energy network and gameplay logic in its own crate. Propose these operations to WS-0 for the first `create:kinetics` v1 table (precise C signatures to be agreed with the Create owner):

| Operation | Evidence / caller | Required behavior |
| --- | --- | --- |
| Register a kinetic generator at a block and set its signed generated speed | Electric motor `getGeneratedSpeed`, `updateGeneratedRotation` | Trigger Create network propagation and stress recalculation; zero output on lost energy |
| Register a kinetic consumer and read speed at its block | Alternator `calculateStressApplied`, New Age coil `calculateStressApplied` | Preserve Create axis/sign, unloaded handling and overstress transitions |
| Read actual and theoretical speed, capacity and stress impact | Alternator/electric motor, generator coil | Distinguish stalled from running networks; no private access to `KineticNetwork` |
| Register processing recipe types and query/execute them against datapack resources | Rolling mill; `cmr` block spout/smithing press; New Age energising | Must preserve recipe order, reload generation, item inputs and outputs, including residual items |
| Publish/require fluid handlers and insert/extract fluid stacks | Enchantment printer and its experience/ink fluids, New Age integrations | Coordinate with WS-2's fluid work; no mod importing Create's Rust types |
| Named item transport hooks for belts, depots, and spouts | Enchantment printer `onItemEnters`/`onItemHeld`, Central Kitchen | Treat transport events and inventory ordering as original Create does |
| Extension point for train graph/bogeys/schedules | Steam 'n' Rails | Defer until WS-3 publishes train services |

The first three rows are the narrow `create:kinetics` v1 boundary. The typed SDK
and Create provider are implemented in issue #67: shaft-connected generators and
consumers participate in the native Create network, with signed fractional RPM,
dynamic stress/capacity updates, physical removal, chunk lifecycle and separate
kinetic NBT. See [MOD-ABI](../MOD-ABI.md#create-kinetics-v1) for the contract.
Other rows remain separate services. The independent DLL fixture passed on the freshly built native host, including signed -32.5/+32.5 RPM, 130/260 SU load/capacity, 292.5 SU overstress, recovery, restart persistence and physical source removal. Original Java-oracle parity is not established.

### M1 order and acceptance tests

1. **More Recipes:** the `mixing/packed_ice` and `mixing/blue_ice` vanilla-item recipes still require the snowman cooler in `FREEZING`; `mixing/frozen_cake` requires `COOLING` and new items. A recipe-only `.mmc` is not viable until WS-2 exposes the custom basin heat check. Start by porting and unit-testing the independent cooler fuel state machine, then register the block, its persistence and heat callback. The server scenario must compare exact ingredient/fluid consumption, heat-state gates and outputs with the NeoForge 1.21.1 release. See coordination request `N:/mmc-coord/requests/WS-4-02.md`.
2. **Data portions of New Age and Crafts & Additions:** scope test recipes that produce items Create already registers. New item/block outputs wait for corresponding content registration; custom rolling/charging/energising are **not** generic Create recipes.
3. **Recycle and Copper & Zinc:** keep original data in ignored jars and record selected recipe ingredients/outputs for testing; copying ARR data or implementing ARR code for a public branch requires a rights review. Reconstructing mechanics from independently established public facts is a separate decision, not permission to copy the files.
4. **Steam 'n' Rails** waits for WS-3. Central Kitchen requires Farmer's Delight compatibility and Create transport hooks. Enchantment Industry has a newer beta than stable release, so implement against the beta's actual method bodies, checking its platform differences.

The root ABI currently loads each `.mmc`'s `data/` as a built-in datapack, but datapack ingestion alone does **not** prove Create supports every recipe type. The current Create implementation has pressing; mixer and crushing-wheel behavior is still under the other workstreams. WS-0 published shared engine test binaries at `N:/mmc-shared/bin/d6e5e8d560/`; M1 processing tests still need WS-2's mixer and the inter-mod heat extension. Later milestones must run targeted `cargo fmt`, `cargo clippy`, `cargo test`, a player-visible bot scenario (including persistence where applicable), and exact original-mod outcome comparison. The survey alone does not prove parity, runtime compatibility or a benchmark improvement. The implemented and tested Create More Recipes subset is recorded separately below.

## Milestone log

### M0: survey and initial service inventory

- Evidence: latest releases checked on Modrinth/CurseForge; all nine release jars inspected by ZIP entries; published source for six addons inspected at the revision hashes above; correct identities verified against the old pack filenames only.
- Result: categorization and source hook list written; `create:kinetics` service requirements handed off through this log. M0 is a source audit; executable parity tests do not apply until there is a port to execute.
- Limitation: a release-matched decompile or tag-by-tag source check remains needed for some mods, especially Enchantment Industry Fabric 2.5.4 and projects with no public source. ARR distribution constraints prevent copying their implementations or assets.
- Next after the survey: build the source-grounded Create More Recipes port, run the bot on WS-0 binaries, then finish its custom processing when WS-2 adds the mixer heat hook. The observed subset and remaining Java oracle gap are recorded below.

### M1: Create More Recipes (in progress, runnable subset)

- Release basis: iglee42's `1.2.1-fix1` NeoForge 1.21.1 jar; method bodies checked in source branch `1.21.1` at `79cc098`. All committed JSON payloads are copied from that released jar, except the pickaxe tag narrowed to the two registered blocks. No original art was committed.
- `mods/create-more-recipes` is a separate native `.mmc`. It registers the snowman cooler (16 facing/heat states), empty snowman cooler, frozen cake/base items, source-defined regular and special fuel tags, one crafting recipe, two original loot tables and the pickaxe tag. The empty cooler loot drops a filled cooler, as the original published table specifies.
- The cooler consumes item fuel, gives back a bucket for powder snow, saves `fuelLevel`/`burnTimeRemaining`/`isCreative` in original Java NBT, preserves existing `Goggles`/`TrainHat` flags, and follows normal/special/creative fuel expiry. Dynamic block-state writes are available; the original contextual collision shape and display/animation mechanics remain unported.
- Verified for the integrated cooler: `cargo test -p create-more-recipes` (11/11 as of the follow-up source-only projectile transition), `cargo fmt --package create-more-recipes -- --check`, `cargo clippy -p create-more-recipes --all-targets -- -D warnings`, and `scripts/pack-mod.ps1 -Crate create-more-recipes` all passed. Gameplay acceptance scenario: `tests/scenarios/ws4-cooler.txt` on WS-4 port 26040 with WS-0 shared `d6e5e8d560` binaries. It checked addon registration, datapack loading, pickaxe tag, original loot, snowball and frozen-cake fueling, powder-snow bucket return, and saved NBT after restart. The released jar was supplied locally through `MODDEDMC_ASSET_JARS`. The passing acceptance log is in `N:/mmc-coord/notes/WS-4-cooler-scenario.log`. An additional scratch copy of `p1a-create.txt` loaded both Create and this addon, and passed the original Create motor/shaft/gear, RPM and restart scenario on port 26042 (`N:/mmc-coord/notes/WS-4-create-compat-scenario.log`). These tests prove only the implemented subset and coexistence with the pinned Create baseline.
- Additional source work: `Cooler::snowball_impact()` from `SnowmanCoolerHandler` ports projectile fuel addition (+80 ticks with 10,000 cap; no fuel change for special/creative), with two focused tests. `src/block_spout.rs` now models the source's 100-tick block-spouting lifecycle, 1,000 mB tank, completion at tick seven, client splash, `ProcessingTicks` NBT/restart quirk and recipe matching. The exact published `grass_block.json` recipe was extracted into `tests/fixtures/ws4-create-more-recipes` and cross-checked against the Rust recipe in a test. This is pure logic; no unsupported `cmr:block_spouting` recipe or unusable Block Spout has been installed in the live addon. `src/smithing_press.rs` now ports the 240-tick SmithingBehaviour cycle, float RPM scaling, belt arrival/HOLD decisions, mid-cycle recipe processing gates, the exact `Running`/`Finished`/`Ticks` NBT fields and conservation of template/addition inventories on simulation or failed recipes. Seven new deterministic tests cover timing, save/restart and consumption. The crate now passes 24 unit tests in total. These machine models remain logic-only until the Create belt/kinetic/recipe/fluid interfaces are available; the projectile event and fluid/recipe interfaces remain pending WS-4-02/03.
- Pending: `WS-4-02` Create cooler-aware basin heat extension and WS-2 mixer, `WS-4-03` entity capture and projectile impact extensions, `WS-4-04` Create belt-processing hooks for Smithing Press, other addon-specific processing machines, original Java-mod oracle comparisons and real-client recording. Full M1 parity is **not yet complete**. M2 and later addons need `WS-4-01` kinetics services.

### M2 preparation: Crafts & Additions electricity (logic only)

- Latest published binary verified: `createaddition` 1.7.2, NeoForge 1.21.1. Exact `ElectricMotorBlockEntity.getEnergyConsumptionRate`, `ElectricMotorBlockEntity.tick`, `AlternatorBlockEntity.getEnergyProductionRate` and `calculateStressApplied` bytecode was inspected with JDK 26 `javap -c -p`. Source checkout head now declares 1.7.3, so 1.7.2 release bytecode is the authority for these methods.
- New independent `mods/createaddition` crate implements configurable energy rates, motor startup/consumption/redstone lifecycle, alternator production and stress in `src/electricity.rs`. The Rust behavior includes the >2-tick start threshold, energy consumption before redstone shutdown, and Java floating-point truncation.
- `InternalEnergyStorage` additionally ports NeoForge receive/extract limits, uncapped internal FE transfer, and the original `energy` NBT key with non-clamped restoration. The release source of `InternalEnergyStorage` is under `com/mrh0/createaddition/energy/`.
- `src/rolling_mill.rs` now ports the independently testable Rolling Mill timer, RPM scaling, missing-recipe retry, nine-slot backpressure, item consumption, output stacking and Java `Timer` NBT. The exact released `data/createaddition/recipe/rolling/copper_ingot.json` is an unshipped test fixture; its 2× copper rod output is verified against the Rust recipe. `getProcessingSpeed()` was checked using `javap -c -p` against the 1.7.2 release jar; full timer/loot/belt runtime still needs original-mod oracle and kinetic/items services. Eight focused tests cover the source-specific cases.
- `cargo test -p createaddition` passed 15/15 and `cargo clippy -p createaddition --all-targets -- -D warnings` passed. This crate deliberately remains an `rlib`; it is **not a runnable `.mmc`**, and no claims about Create network integration or original Java server oracle parity are made. Promotion to a separately packaged mod awaits `WS-4-01` kinetic service and `WS-4-05` generic sided energy/transaction service, source-matched item/block content and scenarios.

### W1 stationary Crafts & Additions checkpoint (issue #67)

The historical logic-only milestone above has been superseded by a native DLL.
The kinetic service (#73) and independent fluid-pump SDK (#122) are merged.
The stationary gameplay checkpoint registers 272 stable states against the 400-state cap.
Fresh/restart diagnostic scenarios passed for motor signed RPM, stress overload and recovery,
alternator FE, rolling copper rods, survival spool linking/unlinking and refunds,
electric pump fluid transfer, and accumulator formation, charge persistence and split.
Post-rebase validation on 94a3f6a9 passed 224 Create and 41 Additions tests and strict Clippy.
At that checkpoint, full Create plus Additions startup was blocked by stock-client carrier exhaustion.
Live diagnostic runs used an uncommitted reduced-registration Create package retaining
the actual kinetic and fluid networks, with the complete Additions package. They do not
establish full-pack coexistence or real-client rendering. See [release inventory](createaddition-1.7.2.md)
for outstanding behavior, data, shared integration boundaries and acceptance criteria.

W1 follow-up: 289 stable states (adds one biomass storage and sixteen barbed wire
states). Diamond grit sandpaper uses the merged synchronous polishing SDK (#137).
263 Create and 42 Additions unit tests and strict Clippy passed on cdea2d0c.
The reduced-registration sandpaper scenario passed fresh polishing, saved input
through restart and breakage on use 1024. Full-pack startup failed before world
initialization; deployer runtime, biomass block fuel and exact barbed-wire
movement slowdown remain unverified or incomplete.

W1 servo follow-up: all 48 release states bring the total to 337/400. The
incarnation-aware bearing service (#157) connects the electrical controller to
Create's actual moving-block ownership, including angle changes and placement.
The reduced-registration servo scenario passed redstone assembly/placement,
empty-hand assembly, persisted ownership over a graceful restart and manual
disassembly after correcting the host's air-stack interaction dispatch. The
diagnostic retains the real Create bearing implementation but omits unrelated
registrations; full-package acceptance, crash recovery, scroll settings and
client rendering are still pending.

W1 digital adapter: registered its single released block state, item and block
entity with the original loot and mining tag (338/400 total). The reduced
Create diagnostic passed registration, identity, loot and graceful restart.
ComputerCraft is absent from the pack, so its conditional recipe and peripheral
are not enabled; Display Link integration and client visuals remain pending.

W1 full-package crafting follow-up: #192 resolved the carrier startup blocker.
The exact release servo motor recipe is now included; the full Create and
Additions packages passed survival crafting and inventory persistence after
restart on shared server 75ec520113e4 (port 25610, seed 20261126).
The full-package machines, pump, accumulator, wires, servo, sandpaper, digital,
electrum, materials and crafting scenarios subsequently passed on the same
shared engine, including restarts. Real-client visuals remain pending.

W1 liquid blaze burner: all 20 release states bring the total to 358/400.
The full-package survival scenario verifies straw conversion, coal and lava
fuel, empty bucket return, 400 mB of saved fuel after six charges, restart,
mining tag and original loot. See the release ledger for hashes and logs.
Shared heat/pipe interfaces, arm integration, extra fluids and client checks
remain pending.

W1 shared heat: Create's `create:heat` v1 table accepts exact heater state
declarations. Liquid burners drive real heated/superheated basin recipes and
boiler passive/active heat; the full-package scenario verified restart and
removal. The New Age heater can declare its existing five states using the same
SDK. No additional block states. Generic pipe filling remains pending.

W1 liquid burner pipe integration: `create:fluid_tanks` v1 declares exact
single-tank states and sided access with guarded NBT updates. The full-package
scenario passed capacity, bidirectional water flow, restart and pumped lava
burning (600 mB consumed, 400 mB retained). No additional states.

W1 Tesla discharge: full chainmail protects any living entity (#316). The
original loud and periodic quiet zap sound packets passed the full-package
fresh/restart scenario along with damage, energy and powered-state decay.
Continuous client ambience, custom Shocking and charging remain pending.

W1 portable energy: the mounted accumulator service now supports docking
opposed interfaces on external bearings. The full-package scenario passed
fresh charging to 2,000,000 FE and restart/disassembly with conserved capacity.
The six interface states bring the total to 364/400; see the release ledger
for artifact hashes and remaining acceptance work.

W1 Shocking: #348's custom effect service now applies the released movement
modifier on Tesla discharge and successful amulet charging. Fresh and restarted
full-package gameplay verified speed zero, chainmail immunity, capacitor charge
and speed recovery after expiry. No new states.

W1 crushing/data: exact release diamond grit and four ochrum/tuff recipe
overrides, material/tool tags and servo loot are included. Full-package gameplay
yielded two grit from two diamonds, electrum from tuff, and retained outputs
through restart. No new states; see the release ledger for evidence and limits.

W1 stationary wrench: inherited motor/alternator directional rotation and
pump facing reversal, with shared survival pickup. Full-package bot scenario
verified actual signed motor speed, retained pump RPM, restart and one-item
pickup of each machine. No new states; exact audio and visual checks pending.

W1 shared item FE capability: owner-scoped v1 service exposes pure inspection,
simulation and proposed replacement stacks; Additions implements the 5000 FE
capacitor with 500 FE/call. SDK and provider tests, plus the existing
fresh/restart Tesla capacitor scenario, passed. New Age cross-DLL use remains
to validate. No new states or host ABI fields.

W1 motor/pump controls: stock-client adjustment uses the released control
faces and speed ranges. Fresh/restart gameplay verified signed motor reversal,
coarse adjustment, pump zero stop/resume, rejected shaft-face clicks and
persistent settings. No new states; original settings-board UI remains a
client check.

W1 wet pump reversal: a waterlogged electric pump at 128 RPM transfers
1250 mB in either direction, preserves waterlogged state and facing on
wrench/restart, and conserves all fluid. Fresh/restart scenario passed on
ef6410af9d14. See release ledger for artifact hashes and log.

W1 additional stationary wrench acceptance: portable interface, Tesla,
rolling mill, barbed wire and liquid burner rotation, accumulator/digital
adapter no-op, restart with stored FE and inventory, and survival pickup
passed. Liquid burner returns the original burner and straw. No new states.

W1 wire audio: release link/remove/reject sound events are emitted via the
native stock-client block sound API; fresh/restart wire scenario verifies
all three paths and unchanged survival refunds and energy transfer. See
release ledger for hashes and local-client sound caveat. No new states.

W1 portable outgoing acceptance: redstone inhibits a docked interface; after
release, the actual copper network delivers 30,000 FE, with zero residual
buffers. Fresh/restart/disassembly preserves all energy and capacity. See
release ledger for the fixture and artifacts. No runtime changes in this test.

W1 full-package polishing and fuel acceptance: handheld and deployer diamond
grit sandpaper pass their 1024-use limit across restart; the native furnace
and smoker consume a pellet at 6400/3200 burn ticks and finish the released
cake-base smoking recipe across restart. See release ledger for logs/hashes.

W1 wire wrench: Create publishes the generic `create:wrench_pickup` v1
preparation service, used by all four wire-node block identities. The source
mode cycle keeps reciprocal links; sneak pickup exchanges an inventory empty
spool for each filled spool, otherwise refunds the released raw wire count.
Fresh/restart bot acceptance verified connector modes and sound, reciprocal
cleanup, one block and exactly one filled spool or four copper wires, and
survival/creative relay pickup. No new states. Inventory compare is guarded;
cross-entity changes and subsequent loot insertion are not crash-atomic.

W1 rolling transport: direct belt input now uses the released rolling mill's
recipe and inventory rules, sharing the existing native hopper path. A fresh
and restarted full-package scenario conserved five copper ingots as ten rods
in the output barrel and rejected a stick. No additional block states; see
the release ledger for artifact hashes and remaining automation checks.

W1 rolling recipe acceptance: all eleven unconditional 1.7.2 recipes passed
fresh/restart with exact input and output counts, including survival funnel
insertion. Five conditional Immersive Engineering recipes remain packaged but
untested without their dependency. No additional states.

W1 stationary wires: reciprocal loaded endpoints project release-derived sag
and connector/relay tip offsets with four colored display models and festive
lights. Headless fresh/restart/removal checks passed with no duplicate or
orphan displays. No added states; graphical fidelity and previews remain open.

W1 held-spool preview uses the selected stack and release curve for
viewer-only, bounded stock-client dust particles. Fresh/restart selection,
slot switching, inventory conservation and link/removal regression passed;
actual particle presentation remains a client check.

Stationary FE boundary (W1/W2/W8): `create:stationary_energy` v1 routes
exact loaded block identities to owner callbacks. The SDK declares one
access/transfer dispatch pair per DLL and one registration per block.
Faces are 0 down, 1 up, 2 north, 3 south, 4 west, 5 east (the target's
queried face). Access returns RECEIVE/EXTRACT bits; transfer uses positive
i64 FE and explicit receive/extract and simulate/commit flags. The provider
returns only committed FE, clamps/rejects bad amounts, and must not call
another endpoint recursively. The registry releases its lock before calling
foreign code and rejects reentrant calls. This is a synchronous one-owner
capability, not a crash-atomic cross-block transaction. Consumers must use
actual acceptance for debit; multi-entity atomic commit is a separate host
requirement. Providers and integrated scenario acceptance are separate slices.

### M2 preparation: New Age generator coil (logic only)

- Source: New Age `1.2.0+mc1.21.1` NeoForge release, public 1.21.1 source `GeneratorCoilBlockEntity`, `RelativeBlockPos` and `ServerConfig` at `57f66eb`. The generator `tick()` bytecode was cross-checked using `javap -c -p` directly on the released jar, including the float multiplication before applying the double `suToEnergy` conversion.
- Independent `mods/create-new-age/src/generator_coil.rs` models the twelve magnet offsets around X/Y/Z shafts, sum of applicable magnet strength plus plain Create stress, energy generation from stress delta and signed RPM, and the one-time `takeGeneratedEnergy` buffer. Config parameters are passed in rather than hardcoded in the port.
- Additional `src/electrical_network.rs` ports `NetworkPathManager` and `NetworkPathConductivityContext` with depth-limited shortest-path BFS, per-edge conductivity saturation/refill, no longer-path fallback, consumer sharing and cached path invalidation. Four regressions cover the original Java edge cases, plus a 2,000-node cold-path topology regression. The Rust BFS now reconstructs from a parent map once, matching Java's `QueueElement` structure instead of cloning a path for each BFS expansion. One debug-build cold-path measurement on the same laptop improved 7,690 µs → 2,793 µs (single samples; **not** a controlled performance benchmark). Its pure caller supplies receiver capacity, not the full external handler API; exact equal-depth tie ordering and original mod integration remain unverified.
- New `src/energy_storage.rs` models `SimpleNetworkEnergyStorage`: 64-bit capacity/FE, disabled input/output, max per-operation transfer, internal bypass, simulation, capacity clamping and snapshot/restore. Five tests include a cross-module network conductivity/energy-conservation check. Caller-side transaction rollback, final-commit hooks, external energy handlers and world connector behavior remain to be integrated.
- `cargo test -p create-new-age` passed 13/13 and `cargo clippy -p create-new-age --all-targets -- -D warnings` passed. This is **only an `rlib`**, not an installable mod; world-level tag/magnet detection, energy transactions and network propagation need `WS-4-01` kinetics and `WS-4-05` generic energy services. No original-mod runtime parity is claimed.

### New Age 1.2.0 release scope (W2, issue #68)

Binary: Modrinth IwtuwMZy, NeoForge 1.21.1; SHA-512 `5075c6482b800af7044b594ad694855e7d56f386cb0354967eafe99d77e84b4e26ee7f880d287672d24d84ea8086fd074b7695e46632f32f215b31ce859ada72`. Source branch 1.21.1 at `57f66ebd5771e24a0ff217942b62ccc5fc3b3815`; release bytecode takes precedence. The branch contains unreleased heat casing and encased heat-pipe variants, absent from the binary registry.

- Blocks (36): `advanced_energiser`, `advanced_motor`, `advanced_motor_extension`, `advanced_solar_heating_plate`, `basic_energiser`, `basic_motor`, `basic_motor_extension`, `basic_solar_heating_plate`, `carbon_brushes`, `copper_wire_block`, `corium`, `electrical_connector`, `fluxuated_magnetite`, `generator_coil`, `heat_pipe`, `heat_pump`, `heater`, `lamp_post`, `layered_magnet`, `magnetite_block`, `netherite_magnet`, `overcharged_diamond_wire_block`, `overcharged_golden_wire_block`, `overcharged_iron_wire_block`, `reactor_casing`, `reactor_fuel_acceptor`, `reactor_glass`, `reactor_heat_vent`, `reactor_rod`, `redstone_magnet`, `reinforced_energiser`, `reinforced_motor`, `solid_corium`, `stirling_engine`, `street_light`, `thorium_ore`.
- Standalone items (18): `overcharged_gold`, `overcharged_iron`, `overcharged_diamond`, `nuclear_fuel`, `thorium`, `radioactive_thorium`, `incomplete_fuel`, `incomplete_reactor_casing`, `incomplete_wire`, `incomplete_enchanted_golden_apple`, `overcharged_iron_sheet`, `overcharged_golden_sheet`, `blank_circuit`, `copper_circuit`, `copper_wire`, `overcharged_iron_wire`, `overcharged_golden_wire`, `overcharged_diamond_wire`. All 36 blocks have item models; no standalone energy battery or registered fluid.
- Block entities (19): `energiser`, `electrical_connector`, `generator_coil`, `carbon_brushes`, `heat_pipe`, `heat_pump`, `heater`, `basic_solar_heating_plate`, `advanced_solar_heating_plate`, `reactor_rod`, `reactor_fuel_acceptor`, `reactor_heat_vent`, `stirling_engine`, `basic_motor`, `advanced_motor`, `reinforced_motor`, `basic_motor_extension`, `advanced_motor_extension`, `street_light`.
- Custom recipe type: `create_new_age:energising`. Other recipes use vanilla or Create types.
- Wire conductivity (FE/t): copper 1024, overcharged iron 2048, gold 4096, diamond 8192 before multiplier.
- Config defaults (server, then client): `suToEnergy` = `0.029296875`, `maxCoils` = `8`, `conductivityMultiplier` = `1.0`, `maxPathfindingDepth` = `24`, `energiserSpeedMultiplier` = `1.0`, `overheatingMultiplier` = `1.0`, `passiveHeatSourceMultiplier` = `1.0`, `passivePipeHeatLoss` = `1.0`, `boilerRequiredHeatMultiplier` = `1.0`, `solarPanelHeatMultiplier` = `1.0`, `maxWireLength` = `16`, `streetLightCapacity` = `10000`, `streetLightLevelExtraction` = `1`, `motorSuMultiplier` = `1.0`, `basicMotorCapacity` = `16000`, `advancedMotorCapacity` = `64000`, `reinforcedMotorCapacity` = `128000`, `basicMotorSpeed` = `128`, `advancedMotorSpeed` = `256`, `reinforcedMotorSpeed` = `256`, `basicMotorStress` = `512`, `advancedMotorStress` = `2048`, `reinforcedMotorStress` = `8192`, `basicMotorExtensionMultiplier` = `2.0`, `advancedMotorExtensionMultiplier` = `8.0`, `basicMotorExtensionExtraCapacity` = `64000`, `advancedMotorExtensionExtraCapacity` = `256000`, `basicMotorExtensionScrollStep` = `1`, `advancedMotorExtensionScrollStep` = `8`, `maxRodsInDirection` = `32`, `radiationDamageExplosionScale` = `2.0`, `radiationDamageExplosionFire` = `true`, `reactorOverheatExplosionMultiplier` = `0.9`, `geigerCounterSounds` = `true`, `nauseaInducingRadiation` = `true`, `ReactorRodHeat` = `30.0`, `ReactorRodHeatLoss` = `25.0`, `wireSectionsPerMeter` = `10`, `wireThickness` = `0.03`.

Release data inventory (paths relative to jar; listing is scope, not implementation):

- `data/create_new_age/loot_table/blocks/advanced_energiser.json`
- `data/create_new_age/loot_table/blocks/advanced_motor.json`
- `data/create_new_age/loot_table/blocks/advanced_motor_extension.json`
- `data/create_new_age/loot_table/blocks/advanced_solar_heating_plate.json`
- `data/create_new_age/loot_table/blocks/basic_energiser.json`
- `data/create_new_age/loot_table/blocks/basic_motor.json`
- `data/create_new_age/loot_table/blocks/basic_motor_extension.json`
- `data/create_new_age/loot_table/blocks/basic_solar_heating_plate.json`
- `data/create_new_age/loot_table/blocks/carbon_brushes.json`
- `data/create_new_age/loot_table/blocks/copper_wire_block.json`
- `data/create_new_age/loot_table/blocks/corium.json`
- `data/create_new_age/loot_table/blocks/electrical_connector.json`
- `data/create_new_age/loot_table/blocks/fluxuated_magnetite.json`
- `data/create_new_age/loot_table/blocks/generator_coil.json`
- `data/create_new_age/loot_table/blocks/heat_pipe.json`
- `data/create_new_age/loot_table/blocks/heat_pump.json`
- `data/create_new_age/loot_table/blocks/heater.json`
- `data/create_new_age/loot_table/blocks/lamp_post.json`
- `data/create_new_age/loot_table/blocks/layered_magnet.json`
- `data/create_new_age/loot_table/blocks/magnetite_block.json`
- `data/create_new_age/loot_table/blocks/netherite_magnet.json`
- `data/create_new_age/loot_table/blocks/overcharged_diamond_wire_block.json`
- `data/create_new_age/loot_table/blocks/overcharged_golden_wire_block.json`
- `data/create_new_age/loot_table/blocks/overcharged_iron_wire_block.json`
- `data/create_new_age/loot_table/blocks/reactor_casing.json`
- `data/create_new_age/loot_table/blocks/reactor_fuel_acceptor.json`
- `data/create_new_age/loot_table/blocks/reactor_glass.json`
- `data/create_new_age/loot_table/blocks/reactor_heat_vent.json`
- `data/create_new_age/loot_table/blocks/reactor_rod.json`
- `data/create_new_age/loot_table/blocks/redstone_magnet.json`
- `data/create_new_age/loot_table/blocks/reinforced_energiser.json`
- `data/create_new_age/loot_table/blocks/reinforced_motor.json`
- `data/create_new_age/loot_table/blocks/solid_corium.json`
- `data/create_new_age/loot_table/blocks/stirling_engine.json`
- `data/create_new_age/loot_table/blocks/street_light.json`
- `data/create_new_age/loot_table/blocks/thorium_ore.json`
- `data/create_new_age/recipe/compacting/blank_circuit.json`
- `data/create_new_age/recipe/crushing/radioactive_thorium.json`
- `data/create_new_age/recipe/cutting/copper_wire.json`
- `data/create_new_age/recipe/cutting/overcharged_golden_wire.json`
- `data/create_new_age/recipe/cutting/overcharged_iron_wire.json`
- `data/create_new_age/recipe/deploying/copper_circuit.json`
- `data/create_new_age/recipe/energising/experience_bottle.json`
- `data/create_new_age/recipe/energising/overcharged_diamond.json`
- `data/create_new_age/recipe/energising/overcharged_gold.json`
- `data/create_new_age/recipe/energising/overcharged_golden_sheet.json`
- `data/create_new_age/recipe/energising/overcharged_iron.json`
- `data/create_new_age/recipe/energising/overcharged_iron_sheet.json`
- `data/create_new_age/recipe/mechanical_crafting/advanced_motor_extension.json`
- `data/create_new_age/recipe/mechanical_crafting/reactor_rod.json`
- `data/create_new_age/recipe/mechanical_crafting/reinforced_motor.json`
- `data/create_new_age/recipe/mixing/thorium.json`
- `data/create_new_age/recipe/pressing/overcharged_golden_sheet.json`
- `data/create_new_age/recipe/pressing/overcharged_iron_sheet.json`
- `data/create_new_age/recipe/sequenced_assembly/enchanted_golden_apple.json`
- `data/create_new_age/recipe/sequenced_assembly/nuclear_fuel.json`
- `data/create_new_age/recipe/sequenced_assembly/overcharged_diamond_wire.json`
- `data/create_new_age/recipe/sequenced_assembly/reactor_casing.json`
- `data/create_new_age/recipe/shaped/advanced_energiser.json`
- `data/create_new_age/recipe/shaped/advanced_motor.json`
- `data/create_new_age/recipe/shaped/advanced_solar_heating_plate.json`
- `data/create_new_age/recipe/shaped/basic_motor.json`
- `data/create_new_age/recipe/shaped/basic_motor_extension.json`
- `data/create_new_age/recipe/shaped/basic_solar_heating_plate.json`
- `data/create_new_age/recipe/shaped/carbon_brushes.json`
- `data/create_new_age/recipe/shaped/copper_wire_block.json`
- `data/create_new_age/recipe/shaped/electrical_connector.json`
- `data/create_new_age/recipe/shaped/fluxuated_magnetite.json`
- `data/create_new_age/recipe/shaped/generator_coil.json`
- `data/create_new_age/recipe/shaped/heat_pipe.json`
- `data/create_new_age/recipe/shaped/heat_pipe_mirrored.json`
- `data/create_new_age/recipe/shaped/heat_pump.json`
- `data/create_new_age/recipe/shaped/heater.json`
- `data/create_new_age/recipe/shaped/lamp_post.json`
- `data/create_new_age/recipe/shaped/layered_magnet.json`
- `data/create_new_age/recipe/shaped/netherite_magnet.json`
- `data/create_new_age/recipe/shaped/overcharged_diamond_wire_block.json`
- `data/create_new_age/recipe/shaped/overcharged_golden_wire_block.json`
- `data/create_new_age/recipe/shaped/overcharged_iron_wire_block.json`
- `data/create_new_age/recipe/shaped/reactor_fuel_acceptor.json`
- `data/create_new_age/recipe/shaped/reactor_glass.json`
- `data/create_new_age/recipe/shaped/redstone_magnet.json`
- `data/create_new_age/recipe/shaped/reinforced_energiser.json`
- `data/create_new_age/recipe/shaped/stirling_engine.json`
- `data/create_new_age/recipe/shaped/street_light.json`
- `data/create_new_age/recipe/shapeless/basic_energiser.json`
- `data/create_new_age/recipe/shapeless/copper_wire.json`
- `data/create_new_age/recipe/shapeless/overcharged_diamond_wire.json`
- `data/create_new_age/recipe/shapeless/overcharged_golden_wire.json`
- `data/create_new_age/recipe/shapeless/overcharged_iron_wire.json`
- `data/create_new_age/recipe/shapeless/reactor_heat_vent.json`
- `data/create_new_age/tags/block/magnet.json`
- `data/create_new_age/tags/block/magnet/force_4.json`
- `data/create_new_age/tags/block/stops_radiation.json`
- `data/create_new_age/tags/item/hazmat_suit.json`
- `data/create_new_age/tags/item/magnet.json`
- `data/create_new_age/tags/item/nuclear/energy_28800.json`
- `data/create_new_age/tags/item/nuclear/fuel.json`
- `data/create_new_age/tags/item/stops_radiation.json`
- `data/minecraft/tags/block/mineable/axe.json`
- `data/minecraft/tags/block/mineable/pickaxe.json`
- `data/minecraft/tags/block/needs_iron_tool.json`
- `data/minecraft/tags/block/needs_stone_tool.json`

World generation: magnetite and thorium configured/placed features. Current W2 implementation: native connector and four wire types, 12 connector states and 12 wire-block states; two-endpoint saved NBT, binding, consumption, break recovery, loaded reciprocal topology and bandwidth budgets. Street lights add 32 states and the released 10,000 FE storage/tick logic. The fresh packed wiring and street-light scenarios passed on port 25620, seed 20261126: reciprocal wire NBT and item conservation through restart and break, lit/unlit carrier transitions, restart persistence, and exact depletion to 0 FE. The street-light test injects energy using NBT; it does not prove generator-to-light transfer. Remaining: wire renderer and selected-inventory auto-unbind, energy producers and Create integration, other machines, radiation, full recipes, world generation, client checks and source/runtime differential evidence.

W2 connected lamp posts add 64 source property states (120 additional states cumulatively), vertical caps, reciprocal horizontal arms, wrench toggling and release-derived multipart models flattened into 34 variants. Source recipe and loot are included. Fresh packed scenario on port 25620, seed 20261126, passed exact carrier assertions for stacked caps, reciprocal horizontal arms, restart and removal after correcting the host placement-face convention and deferred neighbor updates. Strict Clippy and 22 unit tests passed. Wrench, cross-chunk and real-client checks remain pending. Generator and brush power delivery remains outstanding.

### W2 generation, thermal and reactor draft (issue #68)

The following is **compiled/unit-tested, not live-verified**. Native coil/brush power generation uses the shared Create kinetics service and commits accepted receiver energy before charging edge bandwidth. Motors and extensions implement the release's capacities, stress/speed and redstone behavior. The thermal implementation includes connected pipes, heater thresholds, Stirling kinetic generation, reactor fuel insertion/extraction via host item transfer, contiguous-rod fuel distribution, fuel burn/heat, vent extraction, and partial corium ticks. Exact release bytecode establishes rod capacity 345,600 ticks and cooling even when unfueled (the newer source branch differs). The three energiser tiers accept generated FE and register kinetic consumers; their rate/refund model does not implement transported-item conversion. Native server config uses release defaults, with startup overrides for implemented operations. Pipe phase staggering is position-derived, rather than the release's sequential global phase assignment.

State budget: 266 additional states (120 previously merged + 9 coil/brush + 30 motors/extensions + 72 pipe/heater/Stirling + 3 casing/glass/ore + 20 nuclear + 12 energiser), 33/36 block IDs, 18/18 standalone item IDs. The remaining heat pump requires 384 exact states and two solar plates require two more: 652 additional states would exceed the assigned 400. 52 recipe files (30 vanilla crafting, 22 custom), 33 loot tables, 12 tags and six worldgen files are packaged. The ore placements drop the unsupported Create config filter as in native Create zinc; their runtime generation is unverified. Active rods' no-drop behavior is expressed as a state-predicate loot condition, also unverified live.

Evidence on base eab4b13c, engine ecd25fd6148262b41ab8656cfe9b6674d1dcad96: targeted formatting, strict Clippy and 29/29 unit tests passed through the shared gate; optimized Create and New Age packages built, latter 494253 bytes, SHA-256 8eb4ff9ae0489f664bbfc6259b9351a72f4308903ee62f76b67158a359a6d9ff, ZIP integrity check clean, manifest dependency create present. Combined startup on port 25620, seed 20261126, in run/w2-generation-first and run/w2-generation-thermal failed before world registration with `custom block carrier slots exhausted`; Create alone started. Latest package has not been rerun against the same unchanged allocator. Earlier standalone wiring/light/lamp regressions remain valid evidence for their respective merged packages only.

Pending verification: combined generation (magnet strength, wire delivery, removal/restart), motors, Stirling/heat, hopper-fed reactor, energiser storage, all earlier regressions and ore generation; client checks listed separately. Blockers: #72 stock-client carrier capacity and explicit W2 budget increase or equivalent source-preserving representation; shared Create transported-stack processor/hold/atomic conversion and custom assembly integration; raw sky-light and world sky-darkening reads; shared boiler heat-source query; host post-destroy and TNT-style explosion, falling-block/resistance queries and persistent custom radiation effect hooks. Owner-local completion after interfaces includes actual pump/solar registration and ticks, complete energising processing, remaining data and nuclear behavior, controls/rendering/collision/sounds, and live validation. Multi-entity guarded writes are not crash-atomic across saves. No claim of full port or runtime parity.

W2 combined live follow-up: #192 removed the carrier-exhaustion startup crash. On base `e69521cc`, shared engine tree `75ec520113e42752804291a689e672a3fbc49011`, fresh combined generation, thermal and energiser storage scenarios passed including restart (45 and 52 FE/t generation, wire delivery and removal, 32 RPM Stirling operation/cooldown, and 10,000 FE storage clamp/persistence). Create artifact SHA-256 `1AC4CAF6C1F1ABF6118EF9DB38C21E089414FF8FA9C6587D0D05FF20640B87DD`; New Age artifact `79998254B54EC0E45A2BF1D7977C650BD161FDCA452B0CEFADC25CA6A24403B2`. Logs: `run/w2-generation-carrier192/scenario.log`, `run/w2-thermal-carrier192/scenario.log`, `run/w2-energiser-storage-carrier192/scenario.log`. Motor NBT reload previously dropped the registered kinetic node; adopting the new incarnation fixed the regression. With patched New Age artifact `22093F6D620D17792E3121D00D120C27DA0D23C2F867BE26749347366E7E8D6A`, the fresh motor scenario passed -16 RPM, 1024 capacity, redstone disable, restart and zero-FE stop; the reactor scenario passed fuel, active state, heat and restart, after making its registration assertions order-independent. Logs: `run/w2-motors-lifecycle2/scenario.log`, `run/w2-reactor-lifecycle2/scenario.log`. No states added. Client display-carrier and placeholder-asset warnings remain; the host interface dependencies and 400-state cap still prevent full parity.

W2 reload and ore-generation follow-up on base `c79b1c50`: the previous package failed the expanded energiser scenario (lost kinetic registration after NBT reload) and the isolated Stirling reheat assertion. Retaining the position and adopting the replacement entity fixed both: energiser remains at -32 RPM/128 SU with 10,000 FE after reload and restart; Stirling returns to 32 RPM after reheating. Reactor regression also passed. Fresh generated terrain at seed 20261126 yielded 27 magnetite and 27 thorium blocks in the respective queried volumes, with cloned counts verified again after restart. Create artifact SHA-256 `1B0465F43099EF91A87F37087A336C8F20C48A16B9F3C66D5E4B15C091074000`; New Age artifact `A661A69C0F77E15776487D4493160BA38FC508D9821F8347D3CF0CA8EAC4E97F`. Run logs `run/w2-{energiser-storage,thermal,reactor,ore-worldgen}-reload-after/scenario.log`. No added states. Full gated workspace check passed. The ore fixture proves generation and persistence in the sampled region, not the exact release distribution across biomes.

W2 heater integration: the shared Create heat service (#282) now receives all five exact New Age heater state declarations. On base `c8a36907`, engine tree `0ac7362375342fc4e32be64e96c58092f003bc25`, `create-new-age-heater.txt` passed fresh and restart: cold mixer refused processing, heated mixer produced 1,000 mB honey and 50 mB lava, boiler passive heat changed to active heat 1 and 2, superheated output persisted across restart, and zero heat cleared both boiler flags. NBT seeded the actual heater temperature; its tick selected each observed state. Create SHA-256 `D9E7B3FC518FCFF695673C063A97DCA938C9D7DFFD098B589355AB26969B7D02`, New Age `EF94FAF98C538D65C27675A47399D57050507ABCB4A29886E88FC3A3AA983731`, run `run/w2-heater-v1/scenario.log`. No new states. Client visual verification remains pending.

W2 reactor inventory follow-up: exact release `ReactorFuelAcceptorBlockEntity.destroy` drops its single filtered inventory. Fresh scenario v1 reproduced loss of two saved fuel items because the old state had already been replaced at callback time. Reading the old entity NBT and deferring the item spawn to tick fixed v2: dirt rejected, three fuel accepted and persisted, three extracted by a vanilla hopper into a barrel, two subsequent fuel recovered on break, inactive rod loot one item and active rod no additional item. Create SHA-256 `D9E7B3FC518FCFF695673C063A97DCA938C9D7DFFD098B589355AB26969B7D02`; New Age `742B3CC30D853D8B0D6B9F80798EC191860F55F1732076456E0F63D7191EE090`; run `run/w2-reactor-inventory-v2/scenario.log`. No new states. Active rod explosion and cross-save crash atomicity still need host support.

W2 motor-tier acceptance: exact 1.2.0 `MotorBlockEntity.getGeneratedSpeed` bytecode returns signed actualSpeed unchanged (unlike Create creative motor). `create-new-age-motor-tiers.txt` passed on seed 20261126: real 64 RPM coil and copper-wire delivery drove a basic motor at 16 RPM/512 SU using 15 FE/t, with no motor NBT energy injection. Advanced and reinforced fixtures clamp to 320,000 FE (8x rear extension) and 128,000 FE; powered speeds -256 and +256 RPM, capacities 16,384 and 8,192 SU, usage 480 and 240 FE/t. All three persisted across restart. Removing the extension clamped storage to 64,000 FE and output to 2,048 SU; disconnecting and draining the basic motor stopped it. Artifacts Create `D9E7B3FC518FCFF695673C063A97DCA938C9D7DFFD098B589355AB26969B7D02`, New Age `742B3CC30D853D8B0D6B9F80798EC191860F55F1732076456E0F63D7191EE090`; run `run/w2-motor-tiers-v1/scenario.log`. No additional states. Wrench scroll UI and ComputerCraft remain unverified.

W2 heat-source input correction: exact release `CreateNewAge.lambda$initialize$0` returns heater heat ordinal minus one, unlike standard Create burner heat mapping. The previous package failed the fresh/restart 59-unit generation assertions; the corrected `create-new-age-heat-source-input.txt` passed cold -1, seething 59, restart 59, and removal -1. New Age SHA-256 `6D8AAF0D57E8D54176E3E55C9037E15B38BE5412569028C4DC440A3C25374591`; run `run/w2-heat-source-after/scenario.log`. Other registered burners now use the shared heat query. The boiler integration in #286 still uses standard burner values (kindled 1, seething 2); exact New Age values 2 and 3 require the separate numeric service requested on #67. No new states.

W2 thermal activation: the owner approved all 652 additional states on #68, and #295 supplies raw sky brightness and world darkening. All 384 pump states and both solar plate identities now register with their release models and server collision shapes, completing the 36 block identities and 18 standalone item identities, 55 recipe files, 36 loot tables and 12 tags. The pump uses the shared modulo-20 phase and sends heat only through its output face; solar averages adjacent permitted heat, checks overheating, then generates from the sky sample one block above. Both save `heat` and `last` in block NBT. Base `c72e24ba`, Pumpkin gitlink `5ebb857667e47d03da8d3ee43c108451e8b0ba00`, shared server tree `c5a70018b917`: the combined package starts, with 875 states using tracked display fallback across both mods. Fresh pump v2 verified opposing rejection, aligned 30-unit delivery, pickaxe tag, recipe unlock, exact loot and restart with facing=east and west=true retained. Solar v1/v2 verified the actual heat behavior but failed a registration assertion because the harness advances its match cursor and advanced registered before basic. Solar v3 corrected that order and passed 20/60 daytime generation, 0 under enclosed glowstone, restored generation after uncovering, 0 at midnight, both recipe unlocks and pickaxe tags, exact loot and restart (280/1140 stored heat). Create package 3855567 bytes SHA-256 `A42A4BA6AB485C093E2BB17E16ED2BDBF6FD83D5DE553879045C86C85B884548`; final New Age package 801817 bytes SHA-256 `A9B4C2E852FDBC7EA738C8ED615A77097B8515F67C5DDA51ED1570150F815DE1`; logs `run/w2-solar-live-v3/scenario.log` and `run/w2-heat-pump-live-v2/scenario.log`. The five-magnet regression passed on the final artifact, including exact loot, recipe unlocks and restart (`run/w2-thermal-magnet-regression-v1/scenario.log`). Full gated workspace check passed (42 New Age tests). Placeholder assets and client outline/display, goggles, wrench and weather checks remain unverified. Multi-entity heat writes are synchronously guarded but not crash-atomic across saves. Nuclear effects and transport/assembly integration remain open.

### W3 Enchantment Industry grindstone drain (issue #69)

Fabric 2.5.4 bytecode for `GrindstoneDrainBlock`, `MechanicalGrindStoneItem.PlaceContext` and `CEIBlocks` establishes four horizontal states, a single shaft on the facing side, 4 SU/RPM, and replacement of a clicked Create item drain by the combined block facing opposite the player. The registered loot JSON matches the exact release jar and drops one grindstone and one item drain. The drain adds four states; the standalone grindstone has three.

Scenario/persistence evidence: on base `a8901a0e`, shared engine tree `f94ab9d9845e`, CEI artifact SHA-256 `19333646FE298B8FD9CC2B3ED4B2F8BC8892C8849A859AA0FC547B91C57326B0` (117414 bytes), Create artifact `3EF5464F35B6BFA188FB8401BBE822FE70A6AE7DC93260FFAF8B1AD01BAD512E`. `cei-grindstone-drain.txt` passed on port 25630, including survival conversion, exact consumption, 64 RPM/256 SU on the facing side, zero RPM on the other side, and state/stress restoration after restart. Run `run/cei-drain-conversion-v2/scenario.log`; v1's immediate console assertion raced the logged successful result, corrected by awaiting the same assertion. CEI unit tests 18/18 and strict Clippy passed. Grinding, transport, fluid storage/extraction, interaction effects and real-client checks remain pending.

Subsequent W2 evidence: #125 and #129 add reload-aware energising recipe resolution and whole-stack result arithmetic (not belt/depot integration); #131 and #132 add radiation tick, immunity and shielded exposure policy; #133 and #134 model corium changes and rod meltdown; #135 corrects the configured-feature resource path and adds an ore fixture. #138 and #140 test all 384 pump states and solar directional acceptance and heat ordering. #141 packages all 18 exact release pump/solar assets, with matching SHA-256 against the release JAR (509770-byte package). The latest thermal model test milestone passed 37 unit tests and strict Clippy. #144 and the heat-pump fixture specify day/night, directional rejection/transfer and restart persistence, but are not live-executed. Host thermal and nuclear interfaces are tracked in #139; transport and boiler integration are tracked in #67. The 400-state assignment remains unchanged, and widening runtime identity alone does not resolve stock-client carrier exhaustion.

W3 material grinding follow-up: Fabric 2.5.4 bytecode establishes a one-item processing slot, an aligned upper grindstone rotating oppositely, and zero configured processing duration for the four unconditional XP material recipes. Native drain accepts landed material stacks one item at a time and commits consumed input and XP fluid together in guarded block-entity NBT. Fresh `cei-grindstone-materials.txt` (run `run/cei-grindstone-materials-v3/scenario.log`, port 25630) passed: unpowered input survived restart, same-direction shafts refused grinding, four materials yielded 3/27/3/27 mB, 60 mB survived another restart, a two-nugget stack produced exactly 6 more mB, and breaking a stopped drain returned its single stored nugget. CEI package 154620 bytes, SHA-256 `36BE6766FE027FABEECC6DC8ABF31DFBE106D353E4493B25387B2DF00E33BBDD`; 20 unit tests and strict Clippy passed. Initial fixture failed because the summoned item overlapped the upper wheel and its broad assertion matched a registration log; v2 corrected the physical placement and response-specific assertions. No new states. The exact jar declares 1000 mB default and 5000 mB minimum; native uses the declared 1000 mB pending Fabric config oracle. Pipe access, belt/funnel/hopper inputs, nonmaterial grinding, hand grinding, config overrides and render/particle parity remain open. The separate item-entity transfer and deferred drop recovery are not crash-atomic across saves.

W3 drain fluid connection: the Fabric release's getFluidStorage admits the face opposite the horizontal shaft facing. Create now discovers the four CEI states as an optional rear-only tank endpoint, with the same declared-default capacity as CEI. The fresh `cei-grindstone-fluid.txt` scenario passed: a front-connected powered pump leaves 60 mB in the drain; rotation exposes the rear port and transfers 60 mB to a Create tank; the tank retains 60 mB after restart; reversing the pump returns exactly 60 mB to the drain. Fixture seeds fluid NBT to isolate transport. The material-grinding scenario passed again with the new Create package, including restart and removal recovery. Create fluid tests 73/73 and strict Clippy passed; Create package 3583885 bytes SHA-256 `F2FC2B723F287B0C78BD81E9B8FBE09DB7E5124D9462A4FAD3A878C20F4C1D40`, CEI package `36BE6766FE027FABEECC6DC8ABF31DFBE106D353E4493B25387B2DF00E33BBDD`, shared server engine `f94ab9d9845e`. No new states. Capacity configuration oracle, generic grinding, item automation and client appearance remain open.

W3 empty-hand retrieval: exact Fabric `MechanicalGrindstoneBlock` bytecode gates grind damage on successful retrieval, at absolute RPM >= 32 and damage RPM/32, excluding creative players. Native wheel interaction moves the saved input into the clicking hand with guarded removal and synchronous rollback on failed hand writes; the release grind damage type is included. Fresh `cei-grindstone-retrieve.txt` on port 25630 (run `run/cei-grindstone-retrieve-v2/scenario.log`) verified an unpowered pickup with no damage, saved input recovery after restart, 64 RPM/256 SU and health 20 -> 18 on pickup, and no further item or damage on an empty click. V1 verified item retrieval; V2 corrected the gamerule identifier and added health assertions. Base `ba188387`, cached shared server engine `f94ab9d9845e`, CEI package 536975 bytes SHA-256 `E1C28905B2EEA5E2FDD0C4C9688EA24A83E8D08CD1F0FE3081771D113B8A8E09`; 21 unit tests and strict Clippy passed. No new states. This is not a crash-atomic player/world transaction; hand polishing, enchantment grinding, output inventory and real-client checks remain open.

W3 powered hand polishing: the exact Fabric wheel calls Create's first matching sandpaper-polishing recipe for the held item at absolute RPM >= 30 when not sneaking, consumes one ingredient, returns the output and starts a 10-tick item cooldown. Native Create publishes a read-only `create:polishing_recipe` v1 service over saved stack NBT and a synchronous result sink; the CEI mod owns the exchange and emits sanding sound and item particles. Fresh `cei-hand-polishing.txt` (port 25630, `run/cei-hand-polishing-v2/scenario.log`) verified zero and 29 RPM rejection, sneak rejection, exactly one polished rose quartz per click at 30 RPM, persistence of 2 raw/1 polished across restart and final conservation of all three polished items. V1 passed item assertions but expected the wrong signed north-facing motor speed; V2 asserts actual 30 RPM/120 SU. 268 Create and 21 CEI unit tests and strict Clippy passed. Base `26da80ca`, shared engine `f94ab9d9845e`, Create package 3584602 bytes SHA-256 `713494F7664A01C83CD8EB80E3E2794805F80979FAF8BC9025BA25D4ECC3B1CE`, CEI 538848 bytes SHA-256 `E2CE6E8CA2B14A66E9346E9D550810ECF13223F3C8BC95BAB735ECC131DC14AC`. No additional states. Bot received the sanding sound event; exact cooldown timing, particle appearance, creative/offhand, advancement award and real-client audio remain unverified or unimplemented. General enchantment grinding remains open.

W3 single-item disenchanting: Fabric GrindstoneHelper removes noncurse enchantments, preserves curses and unrelated item data, transmutes a curse-free enchanted book, and reconstructs prior-work cost. Handheld processing uses the existing clicked-hand replacement and physical XP orb award; machine processing commits the output and recovered XP fluid in one guarded block-entity write, with release-derived 50-unit processing and 20-unit output delays. Loaded output is retained if the exit is obstructed and ejected into free air along the rotation-dependent side. Fresh `cei-grindstone-disenchant.txt` and `cei-drain-disenchant.txt` both passed, including restart: sword damage 42/custom marker 7 retained, curse retained, sharpness removed, repair cost 15 -> 1, two deterministic one-XP handheld operations, and a book with custom marker 7 yielded one mB and exactly one ejected output after two restarts. Logs: `run/cei-grindstone-disenchant-v1/scenario.log` and `run/cei-drain-disenchant-v1/scenario.log`. 25 CEI unit tests and strict Clippy passed. Base `0d18bb3e`, cached engine `f94ab9d9845e`, Create SHA-256 `713494F7664A01C83CD8EB80E3E2794805F80979FAF8BC9025BA25D4ECC3B1CE`, CEI package 548752 bytes SHA-256 `8360D3BD8DA2F86E134B7916B3BE4A06478C6AD9AF1E5F1F78D7A810886CDEE9`. No new states. Vanilla cost table uses local vanilla definitions as compatibility values; custom enchantments are rejected rather than guessed. Exact legacy min-cost verification, registry-driven custom enchantments, direct mending-aware XP, atomic two-hand repair (requested on #51), belt/funnel routing, capacity oracle, crash atomicity and actual client rendering/audio remain outstanding.

The same artifact also passed the material, empty-hand retrieval and powered hand polishing regression scenarios in `run/cei-materials-disenchant-regression`, `run/cei-retrieve-disenchant-regression` and `run/cei-polish-disenchant-regression`.

W3 automated drain polishing: Fabric 2.5.4 bytecode gives material recipes priority, then automated sandpaper polishing (50 processing units), then disenchanting. Reuses Create's live recipe service (manual-only recipe paths excluded); polishing does not reserve XP fluid. Fresh cei-drain-polishing.txt passed on shared server fe0f15903b14: full 1000 mB tank, same-sign rejection, saved input across restart, counter-rotation, saved obstructed output across restart and exactly one ejected polished rose quartz with unchanged fluid. Log: run/cei-drain-polishing-v1/scenario.log. The drain disenchanting, material grinding and hand polishing regressions also passed (run/*-auto-polish-regression). 25 CEI tests, strict Clippy and incremental pack passed. CEI 549593 bytes SHA256 97496850AF779DF80A9954AEC0479057C68158EF0ACD141FE9A22E45098BDFC3. No new states. Advancement, direct transport, actual client feedback and crash atomicity remain pending.

W2 thermal controls: exact Create 6.0.10 IWrenchable bytecode gives the pump's clockwise rotation about the clicked axis and the New Age Stirling override toggles X/Z. The initial live scenario revealed that the host placement face points toward the clicked block; converting it to Java's outward face fixes normal and sneak pump placement. The corrected fresh/restart fixture passed downward/upward placement, normal wrench rotation and same-axis no-op, unchanged west connection and 30 heat across rotation/restart, Stirling X-to-Z with 30 heat, and survival sneak pickup returning exactly one pump via Create's shared wrench tag. The tag covers the six thermal block identities; real-client sound and visual parity and pickup of the other five remain to check. New Age 43 unit tests; incremental package 803713 bytes SHA-256 9F41A9BFA321FAC5CE48FCAF3A5E54CEB1CD8B0CA31A5C1547C51E8A1B538607; log run/w2-thermal-controls-v2/scenario.log. No added runtime states. The wrench sound uses Create's existing vanilla approximation.

W2 reactor controls: exact release rod, vent and fuel acceptor inherit Create IWrenchable rotation; the jar declares casing as ReactorBlock (not the newer source branch's ReactorCasingBlock), and glass inherits ReactorBlock. Preserve entity NBT on directional/axis changes; casing/glass/vent/acceptor use the existing shared pickup tag. Fresh and restarted controls scenario on 9fd5f200 passed rod X-to-Z with 30 heat, vent east-to-south with 40 heat, acceptor north-to-down with two fuel items retained, active rod rejection, and one-item survival pickup of casing, glass and vent. Active rods override sneak use to PASS; inactive pickup requires state-conditional Create dispatch (#309), since host skips block callbacks during sneak item use. Existing reactor regression passed hopper input, active generation, vent heating, restart and fuel exhaustion. Final Create package 3862880 bytes SHA-256 4776D37A6CECA13889C826A3511F389F9AFF0A24B61A4E5FF3A3A00903D1ABAB; New Age 804050 bytes SHA-256 FD2447ED7D427AAF66F65900D02573810C2A9C20E0A3CA012163B85A0721663B; logs run/w2-reactor-controls-v2/scenario.log and run/w2-reactor-regression-v1/scenario.log. No new runtime states. Manual sound/visual and loaded acceptor pickup checks remain pending. #139 reopened for nuclear host dependencies.

W2 kinetic wrench controls: released GeneratorCoilBlock and CarbonBrushesBlock inherit IWrenchable via IRotate, and EnergiserBlock inherits horizontal-only rotation. MotorExtensionBlock's normal override returns FAIL for its own block entity; the shared pickup tag now covers all generator, brush, energiser, motor and extension identities. Fresh/restart scenario passed coil X-to-Z, brush east-to-south, energiser north-to-east with side-click no-op and 1234 FE retained, extension normal no-op, and one-item survival pickup of all five representative identities. New Age 43 tests and strict Clippy passed, package 805651 bytes SHA-256 4DBA33BA7FC2A2022B03BC8255E25ACCC84B274C68DFC9B6BB560CCC60CFE0D4; Create SHA-256 4776D37A6CECA13889C826A3511F389F9AFF0A24B61A4E5FF3A3A00903D1ABAB; log run/w2-kinetic-wrench-v1/scenario.log. No new states. Other tiers, powered rotation and exact client sound/rendering remain manual checks.

W3 direct drain input: Fabric 2.5.4 exposes a one-item ProcessingInventory on non-bottom faces, with fluid-space admission and no storage extraction; nonmatching inputs process for ten units and pass through unchanged. Create's optional `create:direct_item_input` v1 service registers a selector and synchronous callback (saved block entity NBT, saved stack NBT, receiving face, replacement NBT sink -> accepted count). Create compares and replaces the snapshot before debiting the belt or funnel. CEI shares admission with landed entities. Fresh `cei-drain-belt-input.txt` passed on shared server c5a70018b917: three nuggets on a belt, exactly one held in the stopped drain, restart, counter-rotation and exactly 9 mB. Log: run/cei-drain-belt-input-v1/scenario.log. 281 Create and 26 CEI tests and strict Clippy passed. Base 44bad486; Create 3857305 bytes SHA-256 7EEFECE082F39D656BEA7AE62E5662B6F6E4DA8540E4646ACF58496FC090809E; CEI 550988 bytes SHA-256 0020946F1D68B33A6E5BAFF1C2EBC0F9328882D7D5D1232B34C612233D337E7A. No new states. Fresh cei-drain-funnel-input.txt also passed with the same packages: a two-ingot hand stack supplies exactly one, a second use while occupied consumes nothing, the held ingot survives restart, and counter-rotation ejects exactly one unchanged gold ingot. Log: run/cei-drain-funnel-input-v1/scenario.log. Direct output routing, vanilla hopper support and crash atomicity remain pending.

W3 direct drain output: Create's `create:direct_item_output` v1 service proposes a one-item output and replacement source NBT using current kinetic speed, upper block state/speed and saved source. Create simulates destination admission, reserves source by compare-and-replace, commits the transfer and attempts synchronous rollback on rejection. Matching pulling funnels take priority; direct routes include depots, belts, drains, registered add-on inputs, chutes, funnels, millstones and crusher controllers. Conservative free-air-only fallback remains. Fresh `cei-drain-output-depot.txt` v2 passed on shared server 10ad761367ca (run/cei-drain-output-depot-v2/scenario.log): two occupied depots, ready output retained across restart, west depot cleared, exactly one polished quartz received, east depot unchanged, no dropped duplicate, second restart retained destination. V1 fixture used wrong float formatting and nonempty hand; v2 corrects both. Polishing, disenchanting, funnel-input and belt-input regressions passed (run/*-output-regression/scenario.log). Strict Clippy passed on 0e10e7dc; Create 4043672 bytes SHA256 B775516E2DA1B70FF6AF70AAA92C743239BF78BF92CDA33F9480C733F340A406; CEI 551521 bytes SHA256 40F79EED32D385F6D5D5C6260A99DDBEA3A68D071FEFB907E90289ED5D484D85. No additional states. Only depot and free-air output paths were exercised directly; other output routes, hopper admission, manual visuals and crash atomicity remain unverified.

W2 numeric boiler heat: consume Create's merged #314 extension and declare the release HeaterBlock ordinal-minus-one (-1/0/1/2/3) separately from the unchanged five basin categories. Pipes now read the same numeric provider, retaining passive-tag fallback. Fresh/restart heater fixture passed active heat 1/2/3, passive and cold transitions, 1000 mB honey and 50 mB lava, persisted active heat 3 and cold reset. New Age 43 tests and strict Clippy passed; Create package 3869520 bytes SHA-256 9CAE78913CF1752FA46016E9A436FF41D05AFD96F377622154FCD9E5A413C7D8; New Age 805674 bytes SHA-256 A8FF91E7A3474A857EE7F6BC6EBF36BA79FF974441EA2587BD1C9F6A23F3BAAA. Log run/w2-boiler-numeric-v1/scenario.log. No added states or engine edits.

W2 magnet placement: exact released MagnetPlacementHelper selects the first replaceable position in the clicked coil's twelve-position ring, then checks coils in positive/negative distance order below maxCoils, using each coil's own axis. Tagged block items use the host's real placement and consume one only after successful survival placement; sneaking falls through to normal placement. Unit tests cover ordering, bounds, mixed axes, and no free target. Fresh/restart fixture passed skipping an occupied slot, replacing supported short grass, sequential placement, positive neighbor priority, exact survival inventory, sneak bypass, restart and creative vanilla respawn-anchor placement without consumption. New Age 44 tests and strict Clippy passed. New Age package 807956 bytes SHA-256 14EE6FA4C028F560884935E29F00F3747DCFDEC612ABAD3F50177FCF9B1DC241; Create SHA-256 9CAE78913CF1752FA46016E9A436FF41D05AFD96F377622154FCD9E5A413C7D8. Log run/w2-magnet-assist-v1/scenario.log. No added states. Client ghost placement and exact sound/advancement parity remain to verify; the host placement path is intentionally used instead of raw world writes.

W2 wiring controls: release connector normal wrench toggles inert/pull and retains facing; use guarded replacement with identical saved NBT to keep links intact. StreetLightBlock inherits IWrenchable without directional properties, so normal use is a no-op. Shared pickup tag covers connector, light and post, and normal wrench use checks build permission. Fresh/restart fixture passed connector mode and reciprocal copper links, street-light no-op and 1234 FE, reciprocal lamp-post wrench arms, endpoint removal returning exactly one wire and one connector, light/post pickup and remaining post arm removal. New Age 44 tests and strict Clippy passed; package 808222 bytes SHA-256 0137E72761650841A2FEB4DBFA2D06EF316C388457693CB32CFD3A71A664F90B, Create SHA-256 9CAE78913CF1752FA46016E9A436FF41D05AFD96F377622154FCD9E5A413C7D8. Log run/w2-wire-controls-v1/scenario.log. No new states. Exact sound and real-client feedback remain pending.

W2 value controls: stock-client click fallback follows native Create speed-controller convention on the released active faces. Motor signed RPM changes by 1 (sneak 16), skips zero for selection, clamps to tier limits; extension uses configured percent increments (1/8 by default) and persists stressMultiplier/ScrollValue. Light adjusts 0..15 on horizontal faces and updates the state when powered. Fresh/restart scenario v2 passed 16->17->-15 RPM, basic extension 101% and actual 518 SU, advanced 108%, light 14/15 clamp and retained level 14. V1 exposed that empty-hand use can be delivered as with-item; removing that redundant gate fixed it. Package 811055 bytes SHA-256 A52F08E69C4B8D4CD2AE586A3261325D595C73E4E9754BF52EA28E80536307A9, Create SHA-256 9CAE78913CF1752FA46016E9A436FF41D05AFD96F377622154FCD9E5A413C7D8; shared server c5a70018b917 (pre-#326 while newer shared build was running). Log run/w2-scroll-controls-v2/scenario.log. Native click fallback is not the original wrench-gated scroll board; exact client interaction, clipboard and ComputerCraft integration remain pending.

W2 selected wire cleanup: exact release checks only the selected spool and removes its saved binding when the endpoint is missing or squared distance exceeds three times the configured wire-length squared. Native guarded player slot replacement preserves the entire stack, count and unrelated custom data. Fresh/restart scenario `create-new-age-wire-auto-unbind.txt` passed: deselected binding survives endpoint removal, selecting clears it, distance clears it and emits the leash-break sound and action bar, and a valid binding survives restart until endpoint removal. Count 3 and custom Marker 7 survive all three clears. Log `run/w2-wire-auto-unbind-v1/scenario.log`; New Age 815573 bytes SHA-256 588B242678FB699A5259BD72493CA1413A874EB6B1AAC143B3323D3B6DAC3655; Create SHA-256 9CAE78913CF1752FA46016E9A436FF41D05AFD96F377622154FCD9E5A413C7D8. Full rebased workspace check passed. No new states; exact client wire geometry and preview remain open.

W2 energiser standalone recipes: exact release EnergiserBehaviour checks nonzero actual speed, holds one whole matching stack, reserves configured FE per input item through kinetic ticks, and rolls results once before multiplying by stack count. Native consumes Create's #330 guarded transport service for all 12 energiser states; the saved stack/recipe identity prevents a replacement input inheriting paid energy. Fresh depot/belt scenario on shared server d293bd7a3f8c (#341 engine) passed 128 RPM, starvation of two iron ingots at 1000/2000 FE, restart with the held input and reservation, exactly two overcharged iron with 1 FE left, two gold ingots converted on a moving belt for 4000 FE and delivered/persisted with 1 FE left. New Age package 857017 bytes SHA-256 BD2105DB582EFA785ECDDA3922F99EA79486BD90CA45BAB161AC3D2CA6639FC8; Create package 3981667 bytes SHA-256 506C3CE26E4AA87DA1FD0677491E9B0B8893CE4FFD0C42943C38DADE0B2384D1; log run/w2-energiser-recipes-v1/scenario.log. Full workspace gate passed on base 4f5833ae. Latest shared server rebuild was in progress; #348's new effect service is unrelated to this slice. Capacitor charging, assembly priority/progress, client particles/sound/animation, custom recipe component output and crash-atomic transport remain open. No new states.

W2 nuclear destruction: exact 1.2.0 ReactorRodBlock and CoriumBlock bytecode verifies active-only destruction, removing the rod before the configured TNT explosion, always placing corium afterward, and molten corium's 5% solidification before below-block erosion against a random integer in [2,12). Consumes #331/#337/#341 host APIs, with guarded rod removal on overheat. Fresh/restart nuclear-destruction v2 passed active creative break, inactive break without blast, overheat blast, glass destruction and obsidian preservation, weak support erosion and resistant support retention across two restarts. V1 failed due to fixture timing/compound assertions; v2 waits for setup and exact state acknowledgments and distinguishes blast destruction from air-only (fire may replace glass). Create 4039162 bytes SHA-256 0DAA1848B2E9585AA2F96D63338267A8306EEDA041A8B501191DA88ECEC0F055; New Age 858517 bytes SHA-256 A9304722AD580FF0C2A34E404A96F86B9CF2F7A88C5F784FBBE9E273F25F88F4; log run/w2-nuclear-destruction-v2/scenario.log. Native host power above 64 is explicitly rejected and logged, not clamped; default power is tested. Falling and radiation remain separate dependencies on #139. No new states.

W2 radiation effect: the released CNAEffects bytecode registers harmful radiation_poisoning color 4781378, and RadiationPoisoningEffect applies nausea (400 ticks, same amplifier) and mining fatigue (300, amplifier+1) when missing or below 100, with hidden particles/icons, optional player-only Geiger sound at volume .75/pitch .95-1.05, and magic damage 1+amplifier every 40 entity ticks. Use #348 native persistent custom effect; no vanilla poison substitute. NBT-seeded iron golem v1 and final assets v2 both passed: radiation amplifier 1, hidden nausea 1/fatigue 2, health 100->98, restart retains effects and continues to 96, native clear removes radiation. Final package 868146 bytes SHA-256 EECFCE3EBCBECF90CE7BEC2F15946C157AE0B28F7BFA508CC78E97965D7CE494, Create SHA-256 3E0B1369BB7CF2923B459D58BFD9DDE3D4E9D17F78F77C02C081FC5E5A5B896C, server ef6410af9d14, base da04d967; log run/w2-radiation-effect-assets-v2/scenario.log. Focused fmt, strict Clippy and all 46 New Age tests passed. Exact release sound JSON and OGG hash match generated resource pack; bundled en_us subtitle is not emitted by host (#385). Stock-client custom effect icon suppression remains a native protocol limitation; player sound remains a client check. No new states.

W2 radiation exposure: the release NuclearUtil uses the inflated source AABB, living entity eye position, six unshielded source faces and tag-filtered outline traces to ceil(distance). The native implementation consumes #410 and applies the persistent 400-tick amplifier-1 effect, skipping creative/spectator and fully tagged armor. Active rods pulse every 41 ticks at range 8, solid corium on random ticks at range 8 and molten corium at range 20. Fresh/restart exposure scenario passed exposed golem, complete casing/glass enclosure, full leather hazmat, missing boots exposure, creative immunity, reapplication after restart, intervening glass with open face, removal of glass, and both corium ranges. Create 4070205 bytes SHA-256 518F6C6840DD85DB671889DBD2ABFECCD33C45BFA675B7943FCCEB11ED78168C; New Age 873194 bytes SHA-256 D213DDD43016217B0EDAD958EB914AA1AA3AEA88E575AE3ED776E34458FF8E8C; server 10ad761367ca; source bad178f3, base f7f88e9d; log run/w2-radiation-exposure-v1/scenario.log. Focused fmt, strict Clippy and 46 tests passed. No new states or engine changes. Unavailable rays conservatively prevent exposure; real-client sound and rendering remain pending.

W2 corium gravity: exact 1.2.0 CoriumBlock extends vanilla FallingBlock while SolidCoriumBlock extends Block. Use #375 native exact-state falling transition with a deduplicated two-tick placement/neighbor/load check, canceled on replacement or unload. The host owns the falling entity and exact landed state. Fresh/restart corium-falling v1 passed unsupported placement, supported molten and unsupported solid retention, 80-block in-flight restart and landing, support removal after restart, and both landed molten blocks across a second restart. Server ef6410af9d14, base da04d967; Create 4039089 bytes SHA-256 3E0B1369BB7CF2923B459D58BFD9DDE3D4E9D17F78F77C02C081FC5E5A5B896C; New Age 863668 bytes SHA-256 4BE4CCDBE8F05F7AEF5F5DD8F6D3C13DBB5A77E00E71E8C16B6D1D337944ECFB; log run/w2-corium-falling-v1/scenario.log. No new states. Host checks are queued in the serial content tick rather than native vanilla scheduled-tick persistence; loaded events reconstruct pending checks. Client falling model/display and exact timing still need manual verification. Integrated rerun v2 on 5ba6f18f (base abb7fcf0), with radiation enabled, passed every assertion including both restarts. Create 4097415 bytes SHA-256 C67DC7481419347AAD7A442E89B8AF29FA2318CF836AF243F0232670CFEDAB08; New Age 880438 bytes SHA-256 87C5A67B980181052398B4C9F754A0F2D9036D66B8440F9686C73ECDACE08204; log run/w2-corium-falling-integrated-v2/scenario.log. Full workspace gate passed.

W2 capacitor consumer: stacked on #391/#393 (311d7756). Exact released EnergiserBehaviour gives partially charged item storage priority over recipes; native uses optional createaddition:item_energy v1 resolved at first transport callback, caps each proposed charge by actual RPM, energy available, remaining capacity and provider limits. Create's existing ReplaceHeld commits the matching machine preimage, preserves count/identity and holds the updated stack. Fixed the source's mismatched capacitorModer read key and final-charge transaction early return rather than recreating loss/duplication; timeout never refunds charge already in the item. Cross-DLL fresh/restart scenario passed 1500/5000 FE starvation, restart, exact final charge with 1 FE remaining, preservation of Marker 7, full capacitor belt pass with 1000 FE untouched and Marker 9, second restart. Standalone recipe regression without provider also passed. 47 New Age tests and strict Clippy passed. Create 4039090 bytes SHA-256 4235CF8FFBB56F9A7C1308845B28A7D4A20CC99EDF1E7B8B9BC906C9F119578D; Additions 554486 bytes SHA-256 AF3D927C4107E8B8BF3D764058D9811CF155861B9A0C9B7F4EF0600B4DE28092; New Age 861642 bytes SHA-256 E2FAADE399D8AD2EAABDB8E921D0037510B9C448FDA9E3F1742CD5E6EC90CB17. Logs run/w2-energiser-capacitor-v1/scenario.log, run/w2-energiser-recipes-capacitor-regression-v1/scenario.log. Cross-entity crash atomicity still pending; no new states. Integrated v2 on ba3e9ab8 (base 83f7ab64, merged provider #412) passed all capacitor assertions through two restarts; full rebased workspace gate passed. Create 4097414 bytes SHA-256 AEA343CBEED7E3180540ED436B21B4D691AD9E6B396F8ED30541C32A8B072EA7; Additions 560301 bytes SHA-256 87C9A23367F56BB78BDF9F4EC9499F55E2B0C38BC1807B47BD79DFA76519ADA9; New Age 884321 bytes SHA-256 897D856D91026CE6E07EDA4036159842E73A077ADDC2A55D903C1B6DD2FE7330; log run/w2-energiser-capacitor-integrated-v2/scenario.log.

W2 connected wire projection: release Wire and ClientConfig bytecode confirm 0.9 sag, length/max-length scaling, local-up projection, defaults 10 mesh sections per metre and 0.03 thickness. Stock client uses transient item displays with exact release copper/overcharged iron/gold/diamond textures, connector center and street-light 1/16-block endpoint; one group per reciprocal live graph edge. The approximation uses two segments per block capped at 128, uniform scale and one-second reconciliation without stationary metadata updates; real client mesh/lighting/preview and dense-network performance remain unverified. Fresh/restart scenario create-new-age-wire-visuals.txt passed eight copper and six diamond segments, stable count across refresh, both reconstructed on restart, removal of only the affected link, and no orphan segments after a second restart. Final Create 4039089 bytes SHA-256 3234B0863239D34185D7EBE3874798A98A44CCB74F5430CEEF0CEA70282E5BD8; New Age 872107 bytes SHA-256 E8FF0ECAED8730F82692A08D85EFFD5186E9565AD6D8D39E0D2CA977476AD379; base da04d967, log run/w2-wire-visuals-v1/scenario.log. Generated pack includes all four item definitions, models and textures. Focused rustfmt, strict Clippy and 48 unit tests passed. No new states. Integrated v2 on ffe03c0d (base 95daeeb2) passed all assertions through two restarts and the full rebased workspace gate (49 New Age tests). Create 4097414 bytes SHA-256 5D2F59662EB2FECD62D89A214F2C8039EA184BE9701C1A5EEF88765E47F468B2; New Age 897772 bytes SHA-256 D066002864E25BF0B28317C314E97A37C5A88E4903A59CC28E32460F41D1A51B; log run/w2-wire-visuals-integrated-v2/scenario.log.

W2 energiser completion feedback: consume shouldCreateParticles with a guarded block-entity CAS before emitting six single directed glow particles in the released 0.4-block cube, upward 0.5 velocity, and ender-eye death sound at y-1.4, volume 0.3 pitch 2.0. Flag clears on completion even at needed=0; unit test verifies single consumption without changing energy. Standalone depot and belt recipe scenario extended with two flag-clear assertions passed fresh and restart, 47 tests and strict Clippy. Create 4039089 bytes SHA-256 4284C648CA77ECC0C1737930E5598A7505E0DAD1178E052FFF55D0064A4BBE93; New Age 859847 bytes SHA-256 5BBF508D8E227B390946D6FB010A571A6D5EBB907D1586BEBAA5F2069A7B8749; log run/w2-energiser-feedback-v1/scenario.log. Actual particle appearance and audible playback need a real client. No added states. Full rebased workspace gate passed.

W2 energiser charging visual: released size decays 0.15/tick then lerps by 0.6 toward charge fraction; preserve its 0.12*size width, height 1.3, base y-1.2 via one full-bright light-blue stained-glass block display (stock-client approximation of translucent lightning renderer). Transient display is cleared on state/incarnation change, unload, removal or decay to zero; stable updates are throttled. Fresh/restart depot starvation scenario passed one display, reconstruction after restart and cleanup on completion; belt conversion and completion flag regression also passed. 48 tests and strict Clippy passed. Create 4039089 bytes SHA-256 3E9CDA5F94F66C827D555A63F4EFC7DC0E9883E09A5E25B2582161F9FD2A7AD7; New Age 860250 bytes SHA-256 B58BF732BCDEAAE5487E77AF1BB2B504FFAD1F186DEB4D4703CBE08171E164C3; log run/w2-energiser-beam-v1/scenario.log. No added states. Real-client look and exact lightning shader remain unverified. Integrated v2 on 16dcf8bb (base 1ef8af99) passed the fresh/restart standalone recipe and capacitor scenarios, with beam reconstruction/cleanup, cleared completion flags and exact FE conservation. Create SHA-256 D26DBB3D2B3224D85CFF47386F4B01D91F7DAF5B07083B9E80CF8F04B5FE108E; New Age SHA-256 A8E08B3E39382A05B1021C0080F09202AF39C8B8F97BEF666FF32005D4E8D51E; Additions SHA-256 07F796E98CDFE656A26A5929E68F005144D5869D96704B2A4DC82E515750EF19. Logs run/w2-energiser-feedback-integrated-v2/scenario.log and run/w2-energiser-feedback-capacitor-v2/scenario.log.

W2 machine shafts: released EnergiserRenderer extends ShaftRenderer and StirlingEngineRenderer/Visual uses the Create shaft. Register the shared shaft model with the world-axis quaternion on all 12 energiser states and all three Stirling states. Exact released EnergiserBlock constructor sets hardness 2.5 and blast resistance 1.0; preserve the existing material/sound template. Fresh/restart shaft scenario passed both horizontal energiser axes and X/Y/Z Stirling spin, correct quaternion, one display per machine after restart and display cleanup on removal. Create 4108063 bytes SHA-256 E96D8945EB83EF488E1E5681B3F3F63EEF2064B4972D1653B88460FE97848E8E; New Age 899888 bytes SHA-256 5FAA50665C7927216DA609CC928F35EC00C15E7E35DF13AE2485D1C1D4BBED04; base 9538ba3c; run/w2-shaft-visuals-v1/scenario.log. No new states. Client rendering remains pending. The auxiliary flywheel follow-up below supersedes this gap.

W2 release processing recipes: four fresh/restart scenarios passed using Create 4039089 bytes SHA-256 5897B53D0DEEFCE52EF8F667EC25D92963ED0CF630D85E0676FF9C06CBDA9A9A and New Age 858553 bytes SHA-256 585ADD2440122136F5675BABEA095A1735AEECC1F5719D9E205A04EF85766F84 on ef6410af9d14. Pressed iron/gold sheets, saw copper/iron/gold wire (four each), deployer copper circuit; basin thorium (one bucket consumed, two output) and superheated-only blank circuits (four); mechanical crafter two each reinforced motor, advanced motor extension and reactor rod; crushing 64 thorium yielded 51 experience nuggets, 43 iron nuggets, five radioactive thorium and persisted. Logs run/w2-processing-recipes-v2, run/w2-basin-recipes-v3, run/w2-mechanical-crafting-v2, run/w2-thorium-crushing-v1, each scenario.log. Earlier fixture failures corrected: depot held-stack reinsertion, restart motor readiness, signed north-facing motor and mixer RPM. Crushing verifies observed outputs, not statistical distribution. No source or runtime state changes. Full rebased workspace gate passed for #437.

W2 nuclear fuel assembly acceptance: exact Create 6.0.10 SequencedAssemblyRecipeSerializer codec defaults omitted loops to one (constructor alone defaults five); released New Age nuclear_fuel recipe uses press/deploy iron plate/press. No new production code was needed. Fresh scenario create-new-age-nuclear-fuel-assembly.txt passed native 128 RPM press, intermediate fuel step 1, transfer to depot and restart with exact progress retained, one iron sheet consumed by powered deployer to step 2, final press yields exactly one nuclear fuel without assembly metadata, player inventory retains it across second restart. Base da04d967, server ef6410af9d14; Create 4039089 bytes SHA-256 3E0B1369BB7CF2923B459D58BFD9DDE3D4E9D17F78F77C02C081FC5E5A5B896C; New Age 858538 bytes SHA-256 4425A9C28E85D30187A31D895A8F8E926AB1134A738FCE7DB7F27366A4B00401; log run/w2-nuclear-fuel-assembly-v1/scenario.log. Other three released assemblies require generic external energising and cutting integration (#387). No new states. Root gate currently fails unrelated Saints Dragons formatting (#179).

W2 Stirling auxiliary flywheel: 1/64 exponential RPM chase and signed 0.3-degree-per-RPM tick integration, a separate transient 0.2-scale display and Create flywheel texture. Model geometry and tick-rate presentation are approximations requiring companion-client review. Fresh and restart scenario `run/w2-flywheel-visuals-v1/scenario.log` reached all three axis-specific identity/scale assertions and removal checks. Base b00a8bc7, engine 34c69e9e, New Age 903335 bytes SHA-256 9A7AA985F4067E0D6B9D4F2A2BFB5AFE17285E04B666BF9257B2AB1956B2E9BC, Create 4138170 bytes SHA-256 7F43FD7BBC4BAD0367F06D9D446604064BE17FDA0A496CF3F2AF4A7833996372. No new states. Real-client and dense-machine performance remain unverified.

W2 machine physical properties: exact released GeneratorCoilBlock and CarbonBrushesBlock constructor strengths 2/1 and 2.5/1, and CNABlocks/ReactorBlock single-argument strengths for motors, extensions, thermal machines, reactor rod/vent/acceptor and solar plates. Explicit BlockPhysics overrides replace carrier-derived resistance for 16 identities without adding states. Fresh/restart create-new-age-machine-resistance.txt passed all 32 native resistance readings on shared server 50297f496df8; New Age 904206 bytes SHA-256 0ABDBB631D6D9966592AEE4432C65ED7F5887C08863BCEC2F58E1A166BA45C09; log run/w2-machine-resistance-v1/scenario.log. Hardness/tool requirements registered from release; manual mining-time and sound comparison remains pending.

W2 wiring physical properties: released CNABlocks and Registrate bytecode specify connector strength 0.4 without a required tool; street light copies redstone lamp with lantern sound; lamp post copies Create softMetal (gold block) with gray map color and netherite sound; all four metal wire blocks copy their respective vanilla metals and use copper sound. Native registrations now override physical properties accordingly. Fresh/restart create-new-age-wiring-resistance.txt passed 14/14 resistance readings on shared server 50297f496df8; package 904848 bytes SHA-256 E5099D16F37DFC030890E363D4087D2A076BAB03303CD80DBBF859954EC18B1D, log run/w2-wiring-resistance-v1/scenario.log. Manual mining, sound and map-color verification remains pending; no new states.
