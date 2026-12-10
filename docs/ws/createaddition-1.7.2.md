# Crafts & Additions 1.7.2 acceptance inventory

Target: independently loaded native `createaddition.mmc`; issue #67.
Published NeoForge 1.21.1 binary: Modrinth version `hsjVajlP`, 2026-10-01;
SHA-512 `f3a3ddb5600189da818fc71ea659d17f0d1097c5ad664433eed400b3ecc67d0f9305b348e5b7c5fd872d7a6e51330c7158b3181e77192c576c205a74dd0298ff`.
Source: [1.7.2 changelog revision 1c81fab](https://github.com/mrh0/createaddition/tree/1c81fab);
`gradle.properties` declares 1.7.2. Source and jar are local references only.

## Active registry entries

| Group | IDs within `createaddition:` |
|---|---|
| Kinetic and electrical machines | electric_motor, electric_pump, servo_motor, alternator, rolling_mill, creative_energy |
| Network blocks | connector, small_light_connector, large_connector, redstone_relay, modular_accumulator, portable_energy_interface, digital_adapter |
| Other machines | tesla_coil, liquid_blaze_burner |
| Other blocks | chocolate_cake, honey_cake, barbed_wire, biomass_pellet_block, electrum_block |
| Materials | diamond_grit, biomass, biomass_pellet, electrum_ingot, electrum_nugget, electrum_sheet, zinc_sheet, copper_wire, iron_wire, gold_wire, electrum_wire, copper_rod, iron_rod, gold_rod, electrum_rod, brass_rod, cake_base, cake_base_baked, straw |
| Functional items | capacitor, diamond_grit_sandpaper, electrum_amulet, spool, copper_spool, gold_spool, electrum_spool, festive_spool |
| Fluids and containers | seed_oil, bioethanol, their flowing variants and buckets |
| Effect and damage types | shocking; barbed_wire, tesla_coil |

The 15 machine/network entries have registered block entities; the remaining
five registered blocks do not. All 20 active block IDs, 27 independent item
IDs and two bucket item IDs must be accounted for. Legacy `accumulator`,
`connector_old` and `copper_wire_casing` blockstate assets remain in the jar but
are not active block registrations in CABlocks. The active accumulator is
`modular_accumulator`. Do not revive legacy IDs based on assets alone.

## Data payload

The published binary contains 154 recipe JSON files, 62 tags and 20 loot tables.
Recipe serializer counts:

| Serializer | Files |
|---|---:|
| createaddition:charging | 53 |
| createaddition:liquid_burning | 14 |
| createaddition:rolling | 16 |
| create:compacting / crushing / filling / item_application | 3 / 6 / 3 / 3 |
| create:mechanical_crafting / mixing / pressing | 4 / 19 / 2 |
| minecraft:crafting_shaped / crafting_shapeless / smoking | 15 / 11 / 1 |
| immersiveengineering:mineral_mix / jeed:effect_provider / mekanism:enriching / mekanism:metallurgic_infusing | 1 / 1 / 1 / 1 |

Optional-mod recipes require their matching compatibility conditions.
Custom serializers need executable behavior; packaging JSON is not gameplay
acceptance. Preserve original recipe conditions and tag semantics.

## Common configuration defaults (Java CommonConfig)

| Category | Defaults |
|---|---|
| General | fe_at_max_rpm=480, max_stress=16384, audio_enabled=true |
| Electric motor | motor_rpm_range=256, motor_min_consumption=8, motor_max_input=5000, motor_capacity=5000 |
| Electric pump | pump_rpm_range=256, pump_fe_at_max_rpm=120, pump_max_input=5000, pump_capacity=5000 |
| Alternator | generator_max_output=5000, generator_capacity=5000, generator_efficiency=0.75 |
| Rolling mill | rolling_mill_processing_duration=120, rolling_mill_stress=8 |
| Wires | connector_network_internal_buffer=80000, small_connector_max_input=1000, small_connector_max_output=1000, small_connector_wire_length=16, small_light_connector_consumption=1, large_connector_max_input=5000, large_connector_max_output=5000, large_connector_wire_length=32, connector_ignore_face_check=true, connector_allow_passive_io=true |
| Accumulator | accumulator_max_input=5000, accumulator_max_output=5000, accumulator_capacity=2000000, accumulator_max_height=5, accumulator_max_width=3 |
| Portable energy interface | pei_max_input=5000, pei_max_output=5000 |
| Tesla coil | tesla_coil_max_input=10000, tesla_coil_charge_rate=5000, tesla_coil_recipe_charge_rate=2000, tesla_coil_capacity=40000, tesla_coil_hurt_energy_required=1000, tesla_coil_hurt_range=3, tesla_coil_hurt_mob=3, tesla_coil_effect_time_mob=20, tesla_coil_hurt_player=2, tesla_coil_effect_time_player=20, tesla_coil_fire_cooldown=20 |
| Liquid blaze burner | liquid_blaze_burner_max_liquid_capacity=1000, liquid_blaze_burner_max_heat_capacity=10000 |
| Misc | diamond_grit_sandpaper_uses=1024, barbed_wire_damage=2, amulet_effect_enabled=true, electrum_amulet_charge_rate=2, capacitor_capacity=5000, capacitor_charge_rate=500 |
| Compatibility | docking_connector_capacity=80000 |

Fluid defaults: seed oil viscosity 2000, density 1400; bioethanol viscosity
2500, density 1600. Both have level decrease 2, tick rate 15, slope find
distance 6, explosion resistance 100, one bucket per item stack.

## Current acceptance checkpoint — 2026-12-10

All 15 checklist rows for issue #67 are delivered and verified on merged
main `fdd0328d4c`. The final row combines Ponder and exact placed-wire
rendering (see merged-main acceptance below). All 52 active registry
IDs are present; four additional English translation keys have no registry,
model, texture or data entry in the pinned release. Bioethanol (#1955),
mechanical crafting (#2084), cake ammunition (#2134), grouped machine
ambience (#2757) and native fluid terrain rendering (#2778) have landed.
Optional integrations and crash-only differences remain tracked in #2751.

Ponder: shared player #2823 and Additions storyboards #2837 are merged.
`tests/client/ponder-createaddition-all.txt` passed 462/462 steps twice,
with 24 captures per run and no render errors. The standalone run used
Additions SHA-256 `B2397BB9D058AB343C5F3A7F4A1B1F3037D7A8082C59418915A971D79E82B226`;
report `cache/w9-67-ponder-main-client/26237824f096fb228cabe9d5e04a3cb3/run-000001a25a169b48-5a4a057db1704be095c40ebcec5619ec/report.json`.
All 13 additional unconditional tutorials opened with their localized
titles and captions; the ComputerCraft tutorial remains conditional.
The baseline player applies only `Speed` from `block_entity_data`; these
playback checks alone do not establish exact block-entity animation. The
focused animation candidate below exercises servo `State`, pump `Active`
and portable interface `Distance`/`Timer`.

Placed wire PR #2848 publishes the release's two crossed strips
over 24 sections (48 quads), attachment offsets, sag, endpoint lighting
and seven festive RGB cubes using the generic tracked mesh interface
(#2826). It requires the companion receiver and partial-carrier lighting
fix in #2846. The tested integration `19a31c9794` used Additions SHA-256
`B74DDA3590DFDE99956F9438FA55FBEEE0A6C97A7BD9E0433B5606BD026365C9`, Create
`36116E3D349042BC3A6A77CAE9A5422D0A03E2B3C3238612EF39D49AABDBB29D`, and pack-dev
`C412AFB57C6E5606B7F89E9135458787D077069ECF64C153168C6DC9163FE6BC`.
Both fresh native wire scenarios passed, including restart, selective
removal, private preview and no display entity carriers. Logs:
`run/w9-67-wire-final-visuals/scenario.log` and
`run/w9-67-wire-final-preview/scenario.log`.
The seven isolated 26.3 client scenarios passed 699/699 steps:

| Scenario | Steps | Report directory under `cache/` |
|---|---:|---|
| Copper link | 60/60 | `w9-67-lit-createaddition-wire-link/1a684511dbffe144e73f0f458648ceaf/run-000001a25a479318-2ebd831123d54b2c966fb6b0ce119486/` |
| Gold/electrum variants | 104/104 | `w9-67-lit-createaddition-wire-variants/ed66620d684601fed02b9f856c012c8a/run-000001a25a49b82f-9236b6de8d4841ffa9cde4d681eb44c7/` |
| Wrench/shears | 89/89 | `w9-67-lit-createaddition-wire-wrench/81170a1b1d777efce5d415dd19fd46ab/run-000001a25a4aa8d7-66a5f904617d4da0931886ebebcef1ec/` |
| Held/placed festive wire | 95/95 | `w9-67-lit-createaddition-held-wire/fe5801811e73f3cccf8c3d05b6fd2d23/run-000001a25a4b8ea8-aaf16821604a447f8b83463c4ff3c913/` |
| Horizontal relay | 128/128 | `client-runs/43f28bd99610913579d4632041da6a7d/run-000001a25ac07398-415dc3814e7b4adaa4659428593121a2/` |
| Wall relay | 138/138 | `client-runs/12449d142c6f9594ced6c843295fbda1/run-000001a25ac56252-1d3451f4a7fc432fb1c8735b8537a5ec/` |
| Vertical festive and rising diagonal copper | 85/85 | `w9-67-wire-vertical-slope/b1a51ca6697d95bd4bec6ea92d1206ec/run-000001a25af01046-b01ead95760a41b49707489d9a82f764/` |

Each directory contains `report.json` and the captured frames. Inspected
copper, gold, electrum and festive restart frames show the sagging strips
connecting the actual tips and seven colored bulbs. The completed-frame
probe measures sky light 15 at ordinary wire anchors before and after
restart, block light 11–14 beside an added source and 0 after its removal,
and block 15/sky 0 for festive lamps. The two relay runs used the same
artifacts and integration `0f951affe3` (fixture commit `452d791b7a`).
Both real input paths assert the selected block, separate input/output
mesh keys and 48 quads per link before and after restart. Averaging the
submitted strip vertices at the ends confirms the exact north/south
horizontal relay tips and east/west wall relay tips within 0.000002
blocks. The horizontal relay samples sky 15 at both links, while the
powered wall relay samples sky 14–15 with its redstone block above.
Removing each connector clears only its own mesh. The inspected restart
frames show the wires attached to the two relay sockets. The vertical and
diagonal fixture used the same production artifacts on integration
`0f951affe3` (fixture commit `819e4e4315`). Both actual survival spool
links emitted 48 strip quads; the vertical link's two distinct crossed
strips and its final endpoint vertex match the released coordinates.
The diagonal's lower and upper tips are visible in the inspected frames;
the vertical frame shows all seven colored bulbs and the lower tip but
crops the upper connector. The submitted centerlines of both strips at
all 25 section endpoints agree with the release sag formula within
0.00000011 blocks and the vertex arrays are unchanged across restart.
Selective removal clears the festive strip and all three lamp meshes
without removing the diagonal copper link. Report copy SHA-256
`C192A20AA86627E6AFDBF669A7EA5CE01BBC00603815EF14A0EB4EF65FA67BF0`.
No render errors were reported. The content branch has the same Additions production
tree as tested integration `19a31c9794`; 114 crate tests and strict
Clippy passed.
Both PRs' required Check passed on their recorded heads. The receiver
#2846, placed-wire consumer #2848 and Ponder wire fix #2897 are merged.

### Integrated wire and animation evidence

The refreshed candidate `70c30e7608` against main `d8cf08d366` passed
all ten real 26.3 client scenarios (1,467/1,467 steps): seven placed-wire
fixtures (699), Ponder animation (220), Ponder connector phases (86) and
full playback (462). All ten render-diagnostic assertions passed.
The 53 world-mesh observations exactly matched the earlier verified
reports, including 38 rendered observations (1,416 submitted quads)
and 15 absence observations. Seven completed Ponder wire frames and eight
link meshes exactly matched the source-verified geometry. The independent
animation checker verified 14 completed frames and 63 baked parts.
The [archived candidate ledger](https://github.com/devmogged/moddedMC-rust/blob/bd389de289/docs/ws/createaddition-1.7.2.md)
records all ten individual report hashes, artifact identities, native
scenario results and inspected screenshots. This is candidate evidence,
not a fresh run of merged main.

The remaining animation PR #2934 (`ab24404c74`, base `80ddf351d1`,
engine pin `77ceaa0e77`) preserves the tested Create and Additions trees
and relevant Ponder code. Fresh packages were built from that base plus
the animation commits. Shared server manifest: `d0e55b1f37aea68a`.

| Artifact | SHA-256 |
|---|---|
| pack-dev | `EA092F3834C5E0F284E26D28FFD472861879D070104DDDB2BC4089FE052C71D3` |
| Create .mmc | `617D8F6AC0CC8203604307C7607573E7327E0E6ECB15A10BC489904D0F67672C` |
| Additions .mmc | `D9A34FD79E0792440847710F1517A735FF6E351887D639D6DC3FC709727739B7` |
| Companion jar | `CAEB5606F07AEEE649AC53C522263943E6291AC61ABC5B60AC4855D82D02605A` |

The packages in `cache/67-final-mods` contain the fresh DLLs and match
the earlier integrated non-DLL entries byte-for-byte. Additions passed
114 tests and strict Clippy; companion tests passed (187 pass, one skip)
and testkit compilation passed. Both native wire scenarios passed uncached:
`run/67f-visuals/scenario.log` (SHA-256
`3E034D3289B4E46440CAD679BB029FF342CA69591C93687600423F0FD632E799`)
and `run/67f-preview/scenario.log` (SHA-256
`E2C97B95FEA9AF44DF9E498A2144F08E8BC33E279E85CCC33DA91AEBE75B340D`).

The first fresh animation replay stopped at the default 10-second
deadline for 154 client ticks after 49 passing steps; retained failed
report `cache/67fa.json`, SHA-256
`5BDAD1F4C79B5306D5DED928AD45A0CFE75344C0AEBCFA4F396D9231593B5FEF`.
Commit `ab24404c74` sets explicit 60-second deadlines for 24 long waits,
without changing tick counts or any pose predicate. On the identical
production artifacts, the fresh replay passes 220/220 steps; the independent
release-formula checker passes all 14 completed frames. Report
`cache/67fb.json`, SHA-256
`018E626EFDDA045BCA4C158E1F5E1BF803E9021B5212638D8FAC0C0DA714E212`.
The run includes 14 captures in
`cache/67fb/b1de03194f02def4b56f16ad1b2ce516/run-000001a25d5da9a4-960f1562aaf54dde98c86a9ae639cc7a/`.
Inspected active pump, cumulative servo rotation, engaged interface and
redstone-control frames; assertions distinguish the moving parts from
stationary housings and compare their submitted poses to release formulas.
See the [fresh PR evidence](https://github.com/devmogged/moddedMC-rust/pull/2934#issuecomment-7570802656).

### Refresh after the shared recipe-book and testkit changes

Integration `730f37a269` incorporates main `f76ca34198`, engine
`003d4c3d8f`, and the final Ponder implementation. The shared server manifest
`4322e75b7d91d81f` matches its engine and API trees. Additions 114 tests,
strict Clippy, companion 187 passes/one skip, and testkit compilation passed.
Both rebuilt mod archives match their Cargo DLLs; every other archive entry
matches the previous validated packages byte-for-byte.

| Artifact | SHA-256 |
|---|---|
| pack-dev | `4EF515F672E8AEE00E191325DCFDE4A34B9AEFE55D7EDD7CD3AAEE8050E44216` |
| Create .mmc | `8217AA68628B0FF6E02F715EBF1A61BCA130A55FFD985D1B4067B9F593422338` |
| Additions .mmc | `E1155FC007B72DDE1621C9B15D265A1C354D3C1304AA5B7B491B6E3E2D2419F9` |
| Companion jar | `48DAB267990B9F8FBB61F233F46AA0367F714C125FB8863B10FEF7DE62FD3B70` |

Native scenarios passed uncached: `run/67rv/scenario.log` (wire visuals,
persistence and removal, SHA-256 `F287CB63EC47277B2725664CBA7FA4343E109E436F0617AE9D8271E3EB0D8720`)
and `run/67rp/scenario.log` (private preview and cancellation,
`E6BEB6DE31D0C2227E31BB6F710F8AA694119C086F43D30D63ABBECA232FBDC8`).

The initial connector replay stopped after 43 passing steps at the 180-tick
wait on line 56 (default 10-second deadline, 10019 ms). Its retained report
`cache/67rw.json` has SHA-256
`B586D887013085AC46B5475C1EB66AEC1D97D27A89BABE14FE29A553391F14FD`.
Test-only commit `122a4d7dbf` (PR #2934 head `32cae86985`) gives 26 long
waits in the connector and full-playback fixtures explicit 60-second deadlines;
all tick counts and assertions are unchanged. On the identical production
artifacts, the four refreshed real-client scenarios pass 853/853 steps:

| Fixture | Result | Report and SHA-256 |
|---|---:|---|
| Ponder animations | 220/220 | `cache/67ra.json` / `2033DCDCA09604046EDAB1FF0BC2F560A0663A529249A6C0AF510CAB073C64BB` |
| Ponder connector phases | 86/86 | `cache/67rw2.json` / `628148C16EE59F5C8B5246DA146CB595DD0CD7445FECE1EAA23F13D5D8C6C8EE` |
| Placed vertical and diagonal wire | 85/85 | `cache/67rd.json` / `B6B8BDEA2AFD29EF1002E209F5B73BA201CA81D91C0476A3FB44F6144A4FEB85` |
| All 13 unconditional Ponder scenes | 462/462 | `cache/67rall.json` / `7E7757FAA1F0171ACAE2DE6F8AC5496B331E6F9B9068001174566B7A5222775B` |

All four render-diagnostic assertions passed. The independent animation pose
checker again passed 14 completed frames. All seven connector frame results
and all 14 placed-world mesh results exactly match their prior source-verified
reports. Inspected active pump, cumulative servo rotation, both PEI scenes,
connector reveal/removal, both placed wire variants before/after restart, and
late alternator, accumulator, burner and Tesla playback frames. The earlier
1,467/1,467 full integrated suite remains separate evidence. This refresh is
against the named main base plus the pending animation PR, not merged main.

### Merged-main acceptance — 2026-12-10

The coordinator merged the final animation PR #2934 as `37dd4341a1`.
The full acceptance suite was executed on frozen main `fdd0328d4c`
(engine `003d4c3d8f`), with shared server manifest `46f225197900ae81`
matching the engine and API build inputs. Fresh companion tests passed
(198 pass, one skip), testkit compilation and harness build passed,
and all 114 Additions tests and strict Clippy passed. Both fresh MMC
archives contain their matching Cargo DLLs. Non-DLL entries match the
previous validated packages except two new Create crusher damage-data entries.

| Artifact | SHA-256 |
|---|---|
| pack-dev | `ADFD9D0EE8CB4DD87D2B6C776DBC2EF2C20D20D4FF1E6E0A73DE8E6F989D467E` |
| Create .mmc | `B44FE70F5FDCAF731A61F9FB2C643906EDDA8E7F9FC52DBF58AA8F2A18792107` |
| Additions .mmc | `B141EE627B71FD8ABB3172CB2F491A0436808F9B2FD5C00CFDC5D176CBD2B2D9` |
| Companion jar | `A62212C4D30130E12DCCAA9A3A6F96B0703CD4F823B3F652EBE148FC25B3C134` |

Both native scenarios passed uncached: `run/67m-visuals/scenario.log`
(wire lifecycle/persistence, SHA-256
`4E69E0995E7F3225B7F607F4CF093364C7D4FCD6D8C0F955C80ED1187DA47A87`)
and `run/67m-preview/scenario.log` (private preview/cancellation,
`EDCA99D8D4BCF7BE2D0224CF0B2C445AFB7A21B852993C4064301B69470E0961`).

All ten real 26.3 companion fixtures passed **1,467/1,467** steps:

| Fixture | Result | Report and SHA-256 |
|---|---:|---|
| Ponder animations | 220/220 | `cache/67ma.json` / `20E515C6AD57EFDB4086985306C71B8F88B99E49A32DD07332501CD989C06E2D` |
| Ponder connector phases | 86/86 | `cache/67mw.json` / `CB133A6C9E72A755723949DC92EFCF99A9D0BDB9A509ADB565CE933084A1109E` |
| Vertical/diagonal wire | 85/85 | `cache/67md.json` / `5A26008B4CD727782F9E12110F06A5F945A51C7C6D6A80603FB604576771B364` |
| All 13 unconditional Ponder scenes | 462/462 | `cache/67mall.json` / `09927E282204042556EB12498E42C4E1F2855B9E8C8FD79CB137B6E2889804DE` |
| Placed wire link | 60/60 | `cache/67ml.json` / `1E1B22D9DBC1D97C33F27775E5606C61EC4B9A5C5913CE5BA38290E336ACFB1D` |
| Wire material variants | 104/104 | `cache/67mg.json` / `BDEC6089E9051776BAB9C3256684E35C39AE8C8079272AA01EFA4F0D6339746D` |
| Wrench/shears | 89/89 | `cache/67mx.json` / `22DB430EEE5FFA69CB9AF66B1995202700D6326CFB14B830B2B3AE83A19C5346` |
| Held spool and festive wire | 95/95 | `cache/67mh.json` / `75BD43A83A0388616E7D19A7BF6A60521AC09A090F9D436D2990452775419DA4` |
| Horizontal relay | 128/128 | `cache/67mr.json` / `EFBEDA90EB05A598EF0AD75C5B08EC57ACA787A9208CFEEBE1F9EF7656B84718` |
| Wall relay | 138/138 | `cache/67mb.json` / `2ED0982B01B62A942F4B983A94C33D5D7D375BD9EA15CA96922C148A4BC2D489` |

Every render-diagnostic assertion passed. The 53 complete world-mesh
observations exactly match the prior source-verified reports, including
geometry, textures, anchors, sampled light and mesh absence after removal.
All seven completed Ponder wire frame observations likewise match exactly;
the independent release-formula animation checker passes 14 frames and
63 parts. The reports retain 74 captures. Inspected copper, gold and
electrum restart frames show sagging strips terminating at their connector
tips; the sheared frame shows dropped wire and no remaining link. The
festive preview and restart frames show the colored bulbs, and horizontal
and wall relay restart frames show separate links at the two sockets.
Inspected vertical/diagonal restart, Ponder connector reveal/removal,
pump, servo, portable interface and late tutorial frames complete the
visual checks. No owner manual check remains for this issue.

This is acceptance of the actual merged implementation on the named main
commit; later unrelated main commits are outside this artifact identity.
Mounted overflow models and moving wire presentation remain separately
tracked in #1575; optional integrations and crash-only gaps in #2751.
The stationary-wire and Ponder tests do not establish moving-contraption
appearance.

## Historical main checkpoint — 2026-12-06

The owner-approved logical block-state limit for this issue is 410 (issue
comment 7439420953); this does not change stock-client carrier capacity or
the ABI. The bioethanol native world-fluid implementation and its native and
26.3 client scenarios are in PR #1955, now rebased onto current `main`. The
current README reflects both native fluids and the 410-state budget.
The first current-main changed-package check attempt exited 75 after all
three build slots stayed busy for three minutes. A second attempt acquired a
slot, but `scripts/check.ps1 -Changed` selected the entire workspace because
it classifies `tests/client/createaddition-bioethanol-world.txt` as shared or
unclassified. I interrupted that fallback before Cargo started; no current-main
check or scenario is claimed. The native/client evidence below predates this
rebase; exact integrated reruns and the required Check remain pending. Do not
treat the prior-base evidence as current-main acceptance.

## Acceptance checklist

- [x] Native kinetic service with cross-DLL world scenario and restart (PR #73).
- [ ] Electric motor, alternator and creative energy source: directional
  placement, signed speed, stress, redstone, energy transfer, saved state.
- [ ] Electric pump and servo motor, including controlled rotation and fluids.
- [ ] Rolling mill inventory, automation, all rolling recipes and restart.
- [ ] Connector variants, spools, wire placement/removal, network
  split/merge, capacity and per-side FE transfer, relay redstone, rendering.
- [ ] Modular accumulator multiblock and portable energy interface,
  persistence, contraption movement, input/output conservation.
- [ ] Tesla coil, charging recipes, capacitor and amulet, shocking effect.
- [ ] Liquid burner, fuel recipes, heat and fluid storage, both fluid types.
- [ ] Cakes, barbed wire, sandpaper, biomass fuel, digital adapter and integrations.
- [ ] All registered content and required data files; original Java oracle,
  native scenarios, owner-approved 410-state issue budget, and full-pack coexistence.

## Gameplay checkpoint (in progress)

The kinetic service (PR #73) and additive fluid pump SDK (PR #122) are merged. Native stationary motor/alternator/creative source,
rolling mill, wire graph and connector/spool/relay callbacks, modular accumulator,
capacitor metadata and stationary Tesla discharge have been implemented. There
are 272 registered stable block states (1 electrum, 19 electrical, 4 rolling,
208 wire, 4 accumulator, 12 Tesla, 24 electric pump). Transient wire rotation is not represented
as a Cartesian block-state multiplier; contraption transforms remain unresolved.

Verification after rebase onto 94a3f6a9: 41 Additions and 224 Create unit tests passed; strict Clippy and
gated dev build passed. Both DLLs register after consolidating singleton SDK
placement callbacks. Full combined startup still fails with stock-client carrier
exhaustion (issue #67 comment 7242816788), distinct from runtime ID capacity #72.
A reduced, uncommitted diagnostic Create package retains real kinetics while
omitting unrelated registrations. Diagnostic machine v3 demonstrated signed
speed, overload/recovery, redstone, actual alternator FE, rolling two ingots into
four rods and saved output. It exposed missing restored rolling stress; the
late-registration network reconciliation regression now passes. Diagnostic wire
v1/v2 demonstrated reciprocal endpoints and survival spool consumption/refund
through restart; it exposed reversed placement directions, now fixed in code.
Post-fix diagnostic machine and wire v4 scenarios passed fresh and restart checks.
Accumulator v5 passed formation, actual FE charging, persistence of 7,500,000 FE,
and redistribution to three 2,000,000 FE survivors after member removal. The fix
reads the outgoing entity before removal rather than requiring its changed block
state to match the old entity. Electric pump diagnostic v1 passed actual Create
fluid-network transfer, redstone and restart checks. The diagnostic Create copy
retains real kinetics and fluid networks but omits unrelated registrations; the
complete Additions package is unchanged. These are not full-pack acceptance.
The standard packer still hardcodes release builds; gated dev-profile builds and
fixture packaging with -SkipBuild are used instead. The independent
biomass pellet now uses the original 6400-tick native fuel component; six
unconditional processing/smoking recipes and four tags were restored directly
from the release. Recipe execution and furnace fuel remain to be live-verified.
No Java oracle or real client rendering was performed.

Unresolved shared boundaries: generic sided FE, fluid and contraption operations,
Create held-belt processing, custom status effects and mob equipment inspection.
Tesla currently discharges with source energy/timing and player chainmail checks,
but mob armour immunity, shocking effect, exact emitted light, charging and sound
are not complete. No substitute charging via ground items is implemented.
Accumulator multiblock transfer rollback is guarded but not durable atomicity;
source multi-placement, comparator and CT remain outstanding. Wire presentation,
passive interoperability, unloaded-disk verifier and motion remain outstanding.
Full release acceptance remains unchecked above.

Follow-up: biomass storage block and exact compression recipes, sixteen barbed
wire states with contact damage, and diamond grit sandpaper with its original
recipe and 1024-use limit bring the stable state total to 289/400. The polishing
service SDK is merged in #137. On cdea2d0c, 263 Create and 42 Additions unit
tests and strict Clippy passed; gated dev packaging succeeded. The full combined
scenario failed before initialization with carrier exhaustion
(run/additions-sandpaper-v1/scenario.log). The reduced-registration diagnostic
passed fresh handheld polishing, damage 1023, saved material across restart,
and breakage on use 1024 (run/additions-sandpaper-diagnostic-v1/scenario.log).
This is not deployer runtime or full-pack acceptance. Biomass storage fuel
(57600 ticks), exact barbed-wire stuck movement, and real-client visuals remain
outstanding.

Servo checkpoint: 48 released states bring the total to 337/400. The additive
external bearing service (#157) is merged. The provider uses Create's actual
contraption scan, ownership, displays and placement rather than a simulated
angle-only controller. On the branch rebased onto b4f7c7f6, Create 269/269 and
Additions 49/49 tests and strict Clippy passed; Additions checks were repeated
after correcting empty-hand use with an air stack of nonzero raw count.
Diagnostic v4 failed manual assembly and restart assertions; v5 passed all
checks with the corrected Additions DLL and the prior reduced Create bearing
package (run/additions-servo-diagnostic-v5/scenario.log; port 25610, seed
20261126, shared engine tree f94ab9d9845e). SHA-256: Additions
573c09cb18e7ab6268c8d0bdfadca22816c4d7380d348ec0b8ef710dea2a9671,
diagnostic Create 52fcf0b4b9343171f355777c5562da5d64516dc2ae7bc4c0931b4d1905691c4f.
The bot verified actual moved-block removal, graceful restart ownership and
restoration; the redstone fixture used an axial body. This does not prove
full-package coexistence, negative-angle nonaxial rotation, client settings
and visuals, or cross-chunk crash atomicity.

Real-client `tests/client/createaddition-servo.txt` v2 passed 88/88 on
retained full #2044 artifacts. Opposite redstone inputs set exactly +90
and -90 degrees, assemble the axial body and settle it intact. An actual
survival empty-hand click captures the nonaxial cobblestone, which is
absent as a stationary block before and after reconnect; a second click
restores it. All five screenshots inspected: textured servo and floor,
rotated axial cobblestone/slime, visible captured nonaxial body before
and after restart, and restored stationary body. Exact disc rendering,
other axes, settings boards, collision and sound still need acceptance.
V1 stopped at a numeric formatting mismatch (90f versus 90.0f); v2
accepts either spelling of the same exact target.
Server SHA-256 BC49111FEA7B9C43706E3A7A2721E3677C105B00FB395D8F7389F952B4204DDF;
Create 15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A;
Additions 524A36B229695FF46CCF8E10737F68005EDE722002B0F68BC56F397A575C8536;
harness 7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1.
Evidence `cache/ca-render-final/evidence/servo-client-v2/`;
run `b28d0d356124f82bdaaeaed3eb5ae0e9/run-000001a245d5d961-a54d4bcb35a449469ed6c226055983aa`.

Digital adapter checkpoint: one released state brings the total to 338/400.
Registered the block, item, block entity, pickaxe tag and original loot table.
The release's crafting recipe requires ComputerCraft; it is not loaded in the
current pack. Display Link source and ComputerCraft peripheral integration
remain pending. On d5ddbada, all 49 Additions tests and strict Clippy passed.
The fresh development package (SHA-256
85201ae26c25e06eedf570c5dc6dd3a15e9defcac79b7482287f3c0acdef944e)
passed registration, item grant, block identity, mining tag, exact loot and
restart on the reduced Create diagnostic (SHA-256
52fcf0b4b9343171f355777c5562da5d64516dc2ae7bc4c0931b4d1905691c4f).
Log: run/additions-digital-diagnostic-v1/scenario.log, shared server tree
fe0f15903b14, port 25610. At that checkpoint full-pack acceptance was blocked by #170.

Digital adapter actual-client follow-up: `tests/client/createaddition-digital-adapter.txt`
v5 passed 54/54 using the verified relay v2 full Create/Additions artifacts
(source `47942296e`, engine `c4f6caecc510`). Survival placement consumes one
item, reconnect preserves the model, sustained diamond pickaxe input removes
the block and movement recovers exactly one adapter. All three captures inspected:
textured cube, continuous floor and matching inventory icon; restart daylight
differs. Zero render diagnostics. The 45-tick mining attempt failed; the longer
retry exceeded the default request deadline. A 170-tick input with 60-second
request timeout passed without changing the block or drop assertions. Exact
mining duration, Display Link glyphs and optional ComputerCraft remain open.
Server SHA256 `BC49111FEA7B9C43706E3A7A2721E3677C105B00FB395D8F7389F952B4204DDF`,
Create `15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A`,
Additions `524A36B229695FF46CCF8E10737F68005EDE722002B0F68BC56F397A575C8536`.
Report and captures `cache/ca-render-final/evidence/digital-adapter-v5/`;
run `237073b15ac7bef00b3e94503f515c65/run-000001a244fc40da-ca8bf478151841bb98d8bc2c2ec85802`.

Digital adapter Display Link: retained the compatible, verified #2044 server
and Create/Additions packs identified above. The released 1.7.2 adapter
initializes sixteen transient empty text lines. Actual client scenario
`tests/client/createaddition-digital-display.txt` v4 passed 81/81, including
real survival binding, placement/debit, the native dialog's second-line choice,
strict empty-component checks for rows 2–4 with row 1 preserved, restart and
clearing a newly edited row after 240 server ticks. Four screenshots inspected:
the second choice is visibly focused; the two sign frames show only the
unchanged first line. The shared Display Link uses a generic dialog rather than
the released Create GUI (#71). No optional ComputerCraft claim.
Headless `tests/scenarios/ws4-createaddition-digital-display.txt` v2 also
passed with anchored empty-component assertions and verified nonempty preimages.
The earlier v1 headless regex matched escaped quotes in a nonempty message;
its final refresh check was not valid. The strengthened v2 and graphical v4
both observe the actual cleared component after the nonempty edit.
Graphical v1–v3 were blocked before startup by the machine-wide client slot.
Harness SHA256 `7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1`,
bot `FAF21175921FEBD3570E4C73DFD0E42F33F53BDDC8C09883AC6652ED04CCA5D7`,
companion `CA2516FEB7DEFABA3BA8F9D62E180ADD830E2FB98334A324153FB5B2B9059EF1`.
Compact evidence `cache/ca-render-final/evidence/digital-display-v4/`;
run `8b8cabbaa8c20d63cd658f34ceeba6ba/run-000001a2454814e9-76a8ee6875a24e6caf06e11865ab99fd`.

Full-package servo crafting checkpoint: the exact 1.7.2 JAR recipe uses a
mechanical bearing, electric motor and electron tube. On a6e76c6c, the gated
workspace library tests, Additions strict Clippy and development packaging passed.
After the carrier fix (#192), the full packages booted and the survival bot
crafted one servo motor and retained it through a graceful restart. No unknown
recipe, panic, trap or bot error was observed. Scenario:
tests/scenarios/ws4-createaddition-servo-crafting.txt; log:
run/additions-servo-crafting-full-v1/scenario.log; shared engine 75ec520113e4,
port 25610, seed 20261126. SHA-256: Additions
fb87ec8e9f37fa335cd88b2cc4ddff000af27afdaad9bfbfc8bf3f9110873332,
Create f3d100000028bd2af2d3b68de948fbc5b3c8e497251bd89def6ac51d211afb41.
Full-package follow-up: machines, pump, accumulator, wires, servo, sandpaper,
digital adapter, electrum, materials and crafting regression scenarios passed on
the same packages and shared engine, including graceful restarts. Logs are under
`run/additions-*-full-192-v1/scenario.log`. Real-client visuals remain pending.

Liquid blaze burner checkpoint (358/400 states): all 20 release states, straw
conversion preserving facing, solid and bucket fuel, source heat transitions,
comparator, mining tag, loot and all 14 release liquid-burning recipes are
registered. A full-package survival scenario consumed two straws, coal and a
lava bucket, retained the empty bucket and 400 mB of lava after six 100 mB
charges and restart, and verified the exact burner and straw loot. Scenario:
`tests/scenarios/ws4-createaddition-liquid-burner.txt`; log:
`run/additions-liquid-burner-full-v3/scenario.log`; shared engine 75ec520113e4,
port 25610, seed 20261126. Additions SHA-256:
`c4b91cade5a953bee5e7879e055ba6dc4167f985c24ed450accfe6926a7168a3`;
Create SHA-256: `f3d100000028bd2af2d3b68de948fbc5b3c8e497251bd89def6ac51d211afb41`.
Generic pipe filling, basin/boiler heat recognition, arm interaction, additional
fluid registrations, sounds and real-client rendering remain pending. The host
currently generates a block item even though the released liquid burner has none.

Shared heat checkpoint: `create:heat` v1 registers exact add-on heater states
and reads native or declared heat. All 20 liquid burner states participate in
Create's real basin and boiler calculations. Full-package scenario
`tests/scenarios/ws4-createaddition-heat.txt` passed: no mixing at passive heat,
1000 mB honey with coal, 50 mB lava at creative superheat, boiler passive and
active heat 1/2, retained superheat/output after restart, and heat 0 on removal.
The first fixture assumed the old special fuel tag contained blaze cake; the
6.0.10 JAR instead contains the superheated fuel data map, so the corrected
fixture uses the release's creative cake interaction. Log:
`run/additions-heat-full-v2/scenario.log`, engine 75ec520113e4, port 25610,
seed 20261126. Create SHA-256 `aa6f09757dd10b243ae4271ce2c8e0188abf3b13529233d9d6de4dec465dae31`;
Additions SHA-256 `d38c549a33a98ab7d9424291415f82cc010b32cca0645082f718b5dc63903777`.
No new block states. Pipe filling and arm interaction remain pending.

Pipe checkpoint: `create:fluid_tanks` v1 declares the burner tank on all six
faces with its released 1000 mB capacity. Create performs guarded pipe network
transfers directly on the saved tank. The full-package scenario
`tests/scenarios/ws4-createaddition-liquid-pipes.txt` verified 1250 mB water
split into 1000/250 mB, restart, reverse transfer restoring 1250 mB, then pumped
1000 mB lava into the burner; 600 mB burned and 400 mB remained at kindled heat.
Water remained unburned. The first fixture omitted the source tank's Size and
Height; the corrected fixture checks its initial contents before pumping.
Log: `run/additions-liquid-pipes-full-v3/scenario.log`, engine c5a70018b917,
port 25610, seed 20261126. Create SHA-256
`9434559b472f85b2ac0b0671c1b52158e41b67d915f0c4df5231635d2ebaf9d9`;
Additions SHA-256
`b0f1505eba2aeff9dc51ae754d7f7aea03144786ad3921234f1fb4401716469e`.
Create 278 and Additions 54 library tests passed. No new states. Arm interaction
and native seed oil/bioethanol registration remain pending.

Tesla checkpoint: #316 moved the chainmail check to the shared living armor
query. The subsequent audio slice emits one released `loud_zap` per discharge
with an eligible target and a `little_zap` after 200 powered ticks, then at
random 100–299 powered-tick intervals. The full-package bot scenario
`ws4-createaddition-tesla-armor.txt` verified both sound event packets,
1000 FE per pulse, full chainmail immunity, exposed mob damage, restart and
powered-state decay. Log `run/additions-tesla-audio-v1/scenario.log`, engine
`c5a70018b917`, port 25610, seed 20261126. State count remains 358/400.
Client playback, continuous client ambience, Shocking and charging remain open.

Portable energy checkpoint (364/400 states): registered six released facings,
crafting and loot. The full Create and Additions scenario docks a servo-mounted
interface to its opposed stationary interface, charges a captured accumulator
from 1,900,000 to 2,000,000 FE, restarts, disassembles and verifies the original
capacity and both interface positions. Rebased code bd64c75a passed the root
gate and fresh development packaging. Shared engine ef77c87bc847, port 25610,
seed 20261126; log `run/additions-portable-energy-v3/scenario.log`.
Create SHA-256 `c30f6d44795eb56a036509f66a74b704e0ac212a5ceba0ace20e117d472c5463`;
Additions SHA-256 `b788a89e578d930b11f78b4ff40517fdd57419e7782357dd25dbec7fc79c91b9`.
Other contraption types, outgoing live transfer, real-client extension and
crash atomicity remain unverified.

Shocking checkpoint: registered the released harmful effect through #348, with
the -100 multiply-total movement speed modifier and native duration handling.
The Tesla applies 20 ticks to exposed living targets, and the amulet applies
40 ticks after successful charging. Full-package scenario
`tests/scenarios/ws4-createaddition-shocking.txt` passed: exposed zombie speed
0, full chainmail immunity, expiry restoring 0.23 speed, then after restart
amulet charging 4950 to 5000 FE, player speed 0 and expiry restoring 0.1.
Shared engine ef77c87bc847, port 25610, seed 20261126; log
`run/additions-shocking-v1/scenario.log`. Create SHA-256
`c30f6d44795eb56a036509f66a74b704e0ac212a5ceba0ace20e117d472c5463`;
Additions SHA-256 `8a2b7b990e3207db5450eecda5bcaa436942b4a4155fb579f2f775dc4f5ce5e5`.
No added block states. Real-client effect presentation is tracked separately
under #2082.

Real-client Shocking v1 executed 52 passing steps on retained #2044
artifacts before reconnect was rejected (client timed out). The actual
player and exposed mob had the registered effect and exact zero movement
speed; the armored mob had no effect. Loud zap playback and restored
movement speed after expiry passed. Amulet steps were not run. Server SHA-256
BC49111FEA7B9C43706E3A7A2721E3677C105B00FB395D8F7389F952B4204DDF; Create
15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A; Additions
524A36B229695FF46CCF8E10737F68005EDE722002B0F68BC56F397A575C8536. Evidence
`cache/ca-render-final/evidence/shocking-client-v1/`, run
`6152ee2ebb3240761e69e8b8c4a45d18/run-000001a2464b527b-299a6a3a41844597b4aea36fc56585a9`.

Corrected real-client v2 passed all 101 steps on the 26.3 companion, with
fresh Additions package `A236D26A3C13A061F6393691C5165C008BB233D811B4A9B9EE7841D08680D593`,
Create `15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A`,
server `FC2893A18C4B8FEE23FB75DB9A4E662AF7AB333773C7838ADF8A333680C71CD0`,
and client harness `7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1`.
The checks confirmed actual player and exposed-mob effects, exact zero speed,
full chainmail immunity, expiry and speed restoration, 4950-to-5000 capacitor
charging, amulet tooltip/bar, and saved charge/marker after reconnect. The
inspected Tesla frame has a transient large gold swirl at the upper left that
is absent after expiry; the amulet-active frame shows no status icon. Native
effect icon projection remains open under #2082. The committed scenario now
matches the tested fixture byte for byte (SHA-256
`9A830A31165FB9479C6C61B2321D297BAC2E825E3F26411EA466489CBCF7F0EC`). Report,
client/server logs and all five inspected screenshots are in
`cache/ca-render-final/evidence/shocking-client-v16/`; run
`7a2983e1f59f8c5e75c47d0a76f79b0e/run-000001a2480a42aa-d496c32453fa4011aa560afca2e09c0c`.

Crushing and data checkpoint: restored five release crushing recipes (diamond
grit and the four Create ochrum/tuff overrides), common material/tool tags and
servo loot. On base 2933a957, the full-package scenario
`tests/scenarios/ws4-createaddition-crushing.txt` verified the mining tags,
two diamonds yielding two grit, and a sampled stack of 64 tuff yielding five
electrum nuggets among other outputs. Grit and queued outputs survived restart.
V1 exposed uninitialized kinetic entities; V2 waits for motor readiness and
checks signed speeds. Shared engine ef77c87bc847, port 25610, seed 20261126;
log `run/additions-crushing-v2/scenario.log`. Create SHA-256
`4c08fdff9e447da27540e5617e306e6402b80e207c3458d767aeaf380d31ff6d`;
Additions SHA-256 `f668c4f564a5f0173c1d2537324274ed7b31fc86effe7129988da2d6757b8518`.
The tuff result is a sample of a chance recipe, not a proof of its distribution;
the other override inputs, fan interaction and servo loot need separate tests.

Stationary wrench checkpoint: release motor and alternator inherit directional
axis rotation; Create 6.0.10 PumpBlock bytecode explicitly reverses facing.
The full-package `ws4-createaddition-wrench.txt` scenario passed motor north
to east (-64 to +64 actual RPM), same-axis no-op, alternator east to south,
pump north to south at 128 RPM, restart and one-item survival sneak pickup
for all three. No new states. Log `run/additions-wrench-v1/scenario.log`;
Additions SHA-256 `3e41e4c6a9f7675538ff17f96bb231e1fb377463fc7bc5df7dde8089ae1650f8`,
Create SHA-256 `4c08fdff9e447da27540e5617e306e6402b80e207c3458d767aeaf380d31ff6d`.
The fixture used the previous Create package, not the newer display-only
changes. Exact wrench audio, wet pump reversal and live reverse flow remain
to verify, as do player-facing RPM controls.

Item FE service checkpoint: the additive `item_energy` v1 SDK supports
owner-scoped pure inspect and simulation/replacement proposals. Additions
publishes `createaddition:item_energy` for the released capacitor only,
preserving count and unrelated components, with 500 FE per call and 5000 FE
capacity. SDK tests cover rejection of inconsistent proposals; provider tests
cover simulation and original NBT preservation. Focused API (58 tests) and
Additions (61 tests) checks passed, and the existing Tesla capacitor
fresh/restart/belt scenario passed on the provider build. Log
`run/additions-capacitor-service-v1/scenario.log`, engine ef6410af9d14,
port 25610, seed 20261126. Additions SHA-256
`781c7ee363c1ecbadb732a1fef892a7535c966fa470fcb467023889821e6f319`,
Create SHA-256 `0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`.
Cross-DLL New Age consumer acceptance is pending; no new states or host ABI
fields. Consumers must validate stack identity/count and guard the preimage
before committing and debiting the source. This is not arbitrary Forge FE
capability discovery.

RPM control checkpoint: the rear motor face and the pump's perpendicular
faces expose signed and unsigned speed adjustment respectively, using the
stock-client click convention (sneak for coarse steps). The motor's released
settings board skips zero; the pump allows zero. The fresh full-package
`ws4-createaddition-speed-controls.txt` scenario passed on base da04d967,
including 32 to 33 RPM, rejection of the shaft face, signed 1 to -1 crossing,
coarse -17, pump stop at 0 and resume at 1, and both settings after restart.
No new states. Log `run/additions-speed-controls-v2/scenario.log`; shared
engine ef6410af9d14, port 25610, seed 20261126. Create SHA-256
`0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`;
Additions SHA-256 `3fc7fa1c074261e5ea7154e309f20d85465460530501e010782ae65065db37b0`.
The original Create scroll/settings UI and visual feedback still need a
companion client; the stock click convention is not identical to that UI.

Wet pump wrench checkpoint: `ws4-createaddition-pump-wrench-flow.txt` passed
on base da04d967 with the existing wrench implementation. A waterlogged
pump at 128 RPM moved 1250 mB east, reversed via the wrench and returned
all 1250 mB west; the opposite tank was empty after each transfer. Restart
preserved west-facing waterlogged state and RPM, and another wrench click
returned all water east. Shared engine ef6410af9d14, port 25610, seed 20261126;
log `run/additions-pump-reverse-v1/scenario.log`. Create SHA-256
`0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`;
Additions SHA-256 `54973cc16abd184e24733d1906ce66ceba025d6e96acfc4d55e334d3eb51578e`.
This build was taken from the base before the speed-control patch, which does
not change wrench rotation. Client sound and visual checks remain.

Additional wrench checkpoint: `ws4-createaddition-extra-wrench.txt` passed
portable interface and Tesla directional rotation, horizontal rolling mill,
barbed wire and liquid burner rotation, and accumulator/digital adapter no-op.
Tesla FE 1234, accumulator FE 123456 and two rolling mill copper inputs
survived rotation and restart. Survival sneak-wrench returned one of each
applicable block and the original blaze burner plus straw for the liquid
burner. No new states. Log `run/additions-extra-wrench-v1/scenario.log`;
shared engine ef6410af9d14, port 25610, seed 20261126, base da04d967.
Additions SHA-256 `8b90b27d68f97d1fe534da14fbef0d521b7a61ffd84bf6ffcac91b027d30d2a2`;
Create SHA-256 `0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`.
Connector/relay custom wire refunds and client sound fidelity remain separate.

Wire audio checkpoint: the released 1.7.2 WireSpool bytecode selects
xylophone at pitch 1.0 for link, 0.5 for remove, and didgeridoo for rejection
(volume 0.7). The native server sound API delivers the equivalent nearby
stock-client packets instead of the original local-client-only call. The
`ws4-createaddition-wires.txt` fresh/restart scenario passed link, duplicate
rejection, remove and empty-remover rejection audio with the original
survival spool/refund and energy-network checks. The first fixture had an
incorrect namespace in the bot's vanilla sound log; corrected V2 passed.
Log `run/additions-wire-audio-v2/scenario.log`; shared engine ef6410af9d14,
port 25610, seed 20261126. Additions SHA-256
`dbb662d333c5d766d5288bccac9d8774430d76638a3a4b2deba541f37c0955e8`,
Create SHA-256 `0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`.
No new states. The release has no automatic selected-spool unbinding tick;
do not import New Age's distinct behavior. Real-client sound locality,
volume/pitch and wire geometry remain to verify.

Portable energy outgoing checkpoint: `ws4-createaddition-portable-outgoing.txt`
passed with a captured 30,000 FE accumulator, opposed portable interfaces,
and real pull/push copper wire endpoints. Redstone inhibited extraction;
removal delivered exactly 30,000 FE to the stationary accumulator with both
wire buffers zero. Restart and disassembly preserved destination energy and
the empty mounted source's 2,000,000 FE capacity. V1 placed the source above
the servo, allowing its own 5000 FE buffer to charge before assembly; V2
isolates the source from the servo and initializes the destination NBT.
Log `run/additions-portable-outgoing-v2/scenario.log`, shared engine ef6410af9d14,
port 25610, seed 20261126. Base da04d967 package SHA-256: Additions
`ad969a98814ab95e80bc03e428dca57709bd12d863927987128727f0cdfe6f2d`, Create
`0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`.
Other contraption kinds, exact client extension and crash atomicity remain open.

Full-package polishing and fuel checkpoint: `ws4-createaddition-deployer-polishing.txt`
passed diamond-grit sandpaper wear 1022 -> 1023 -> broken on use 1024,
two actual polished rose quartz outputs, restart and rejection after break.
The original handheld scenario also passed with full Create and Additions
registrations. `ws4-createaddition-biomass-fuel.txt` passed native furnace
6400 burn ticks and smoker 3200 burn ticks, three iron ingots and three
released baked cake bases after restart, with a single pellet consumed in each.
Logs `run/additions-deployer-polish-v1/scenario.log`,
`run/additions-handheld-full-v1/scenario.log`,
`run/additions-biomass-fuel-v1/scenario.log`; shared engine ef6410af9d14,
port 25610, seed 20261126, base da04d967. Additions SHA-256
`0e2fdd1aa82add4d7e19da290b5b719650cd220f2ac9cd8030f1ec9ee6b58921`;
Create SHA-256 `0c1cd341df66fc33a56f9de0ba97dfcf08ab5eea6a071f57022e843d67aa281a`.
Biomass block fuel and actual cake consumption still require shared host hooks.

Wire wrench checkpoint: the new `create:wrench_pickup` v1 service (#401)
prepares registered, tagged blocks before Create's sneak-item pickup. Normal
connector wrench cycles retain links and emit the released bone-block sound.
Fresh/restart `ws4-createaddition-wire-wrench.txt` V3 passed all three modes,
reciprocal cleanup, one connector plus one filled spool against one consumed
empty spool, one connector plus four raw wires without an empty spool, and
relay pickup with the correct survival and creative refunds. V1 exposed
placement timing and the host's skip of block-use on sneak-item clicks; V2
used the shared Create hook and passed connector checks. V3 adds relay checks.
Log `run/additions-wire-wrench-v3/scenario.log`, shared engine ef6410af9d14,
port 25610, seed 20261126. Create SHA-256
`4e795b1a1addebc19004aeaa30b803f2037b39ed3fd397493356467d1ec60fd7`,
Additions SHA-256 `d1252d315647e1a43b52552fbf034daf035fe2a4aef4ddfb041a00afaa683331`.
Strict focused Clippy and 299 Create, 56 API and 60 Additions unit tests passed.
No new states. Multi-entity graph/inventory updates remain non-crash-atomic;
client wire rendering and exact pickup audio remain to verify.

Wire cut audio follow-up: V4 adds survival shearing (both released chain-break
and sheep-shear packets, one four-wire ground stack, reciprocal unlink) and
connected creative player break (chain-break packet, no retained remote link).
All V3 assertions also passed. Log `run/additions-wire-wrench-v4/scenario.log`;
Additions SHA-256 `4812fde75de1cdf5ce6a65dd093b25b1f0cc00a65d420c535c5b55d418a44242`.
60 focused tests and strict Clippy passed; no added states. Sound pitch is
sampled within the source range, not from the Java world's random stream.

Rolling transport checkpoint: the released RollingMillBlockEntity registers
DirectBeltInputBehaviour. All four native facing states now declare the existing
Create direct item-input service. The recipe-checked pure NBT proposal preserves
other entity fields and returns only the accepted count, including partial
stacks; Create commits the exact destination before debiting transport.
Fresh/restart `ws4-createaddition-rolling-transport.txt` V2 passed with three
copper ingots from a running belt and two from a vanilla hopper; the stopped
mill retained all five across restart, rejected a stick, and delivered exactly
ten copper rods through its output hopper to a barrel. Both mill inventories
were empty afterward. V1 failed at belt construction (the bot had no standing
platform); V2 adds a platform and waits for the two actual shaft states.
Log `run/additions-rolling-transport-v2/scenario.log`, engine 10ad761367ca,
port 25610, seed 20261126, base a1c62ae5. Create SHA-256
`d94b64be3b9d67b48898f52044a1af7a043c8d72a521a996430a761fd28a494e`;
Additions SHA-256 `b5b96d23763b0d5176a7f863b9058dc8bc89f37d6fa2632bfe47479bf0a445ca`.
No new states. Direct funnel acceptance, all recipe variants and real-client
roller/particle/sound checks remain separate evidence requirements.

Rolling recipe and funnel acceptance: the 1.7.2 archive contains 16 rolling
recipes: 11 unconditional (five rods, four wires, bamboo and paper straw) and
five conditional Immersive Engineering recipes. All 16 JSON files are present.
Fresh/restart `ws4-createaddition-rolling-recipes.txt` passed all 11 active
recipes using the same fresh packages and engine as the rolling-transport V2
run. A survival funnel consumed exactly one copper ingot from the player;
ten other stopped mills were fed by native hoppers. Every exact ingredient
survived restart and produced the released output and count (two rods/wires,
one straw), leaving its input empty. Log `run/additions-rolling-recipes-v1/scenario.log`,
base 330044ef. Optional Immersive Engineering execution is not tested because
that mod is absent. Roller rendering, audio and crash atomicity remain open.

Stationary wire projection: released connector and relay offsets, parabolic
vertical term, sinusoidal hang and four wire colors drive stock-client item
displays. Only reciprocal links between loaded endpoints are projected, with
no extra block states. The Java renderer's 24 sections are approximated by
two segments per block (bounded to 2–64); the display API's uniform scale
also approximates wire thickness. Festive wires include seven colored lights.
The fresh/restart/removal scenario `ws4-createaddition-wire-visuals.txt`
passed all four three-block links (six segments each), seven festive lights,
stable counts, restart rebuild and removal without stale entities.
The generated pack contains all seven item definitions, models and textures.
Log `run/additions-wire-visuals-v1/scenario.log`, port 25610, seed 20261126,
base a6afad25. Additions SHA-256
`33553a8bc05a5829879ac78f59a54ea3536a5e265a16a42924e85f20b9b9dead`;
Create SHA-256 `d94b64be3b9d67b48898f52044a1af7a043c8d72a521a996430a761fd28a494e`.
Headless evidence does not establish graphical fidelity, full-bright festive
lights, held-spool preview, one-unloaded-end fallback or moving wires.

Held spool preview: the release's selected filled spool and connector slot
control a viewer-only dust curve with the original endpoint, hang and color
math, including festive accents. Stock clients receive particles rather than
the Java mesh; bounded to 32 blocks, 65 curve samples and seven optional
lights per refresh (four refreshes per second). The preview never creates a
graph edge or saved display and stops emitting when the player switches
slots, removes the spool, unselects or loses the endpoint. Existing wire
regression and `ws4-createaddition-wire-preview.txt` fresh/restart passed:
selection persisted without consuming the spool, the graph remained empty
until the second click, slot switching preserved the selection, linking
exchanged exactly one festive spool and removal cleared the displays.
Geometry and selection admission have unit tests. Logs
`run/additions-preview-wire-regression-v1/scenario.log` and
`run/additions-wire-preview-v1/scenario.log`, engine 50297f496df8,
port 25610, seed 20261126, base 2b06d81e. Additions SHA-256
`cc684029a7d72884e5b2f5859bcebd521ddd865059111c0b9e041defd7cc6f6f`;
Create SHA-256 `d94b64be3b9d67b48898f52044a1af7a043c8d72a521a996430a761fd28a494e`.
The bot does not decode particle packets; private delivery and appearance
still need an official-client check. Particles can linger briefly.

Cross-DLL capacitor acceptance: W2's #420 is merged as de15d523. Its integrated
fresh/two-restart test with merged #391/#412 charged 1500/5000 FE, preserved
the held stack and Marker 7, completed exactly with 1 FE remaining, and passed
a full capacitor along a belt without consuming the energiser's 1000 FE.
See the W2 evidence and hashes in create-addons.md. Generic block FE, forced
crash atomicity and real-client checks remain open.

Stationary FE: #458 exposes the shared sided synchronous capability, and
#460 (ca93df1d) registers eight Additions leaf stores and routes wire
connections through it. Direct producer output now routes foreign and
non-machine receivers via that same service after releasing the machine
cache lock; finite sources reserve FE and refund any unaccepted remainder.
Fresh/restart `ws4-createaddition-stationary-output.txt` V2 passed with
exactly 5000 FE moving from a stopped alternator to an accumulator and then
a Tesla coil, both sources empty after the transfer and after restart.
V1 failed only the initial RPM assertion because the kinetics command ran
before registration; V2 waits for the initial 16 RPM reading.
Log `run/ca-stationary-output-v2/scenario.log`, port 25610, seed 20261126.
Create SHA-256 `02b97b0e049a3f94ad0ea0a40463b7a4bfef001405e9edbd7a76583b39b47eae`;
Additions SHA-256 `4d951b3b8ade2c6177cc5ad96b9f21f9b5c37ea904fb0726a7d6fb6ef9ac757d`.
Cross-DLL stationary consumers and crash-atomic source/target commit remain
separate acceptance requirements.

Adjacent connector FE: the released connector actively calls its neighbor's
passive receive/extract capability. Resolve two Additions endpoints inside the
same graph lock, with both endpoints' support faces, modes and transfer limits,
instead of rejecting the reentrant call. A graph unit test verifies partial
acceptance and saved buffer conservation. Fresh/restart scenario
`ws4-createaddition-adjacent-connectors.txt` delivered exactly 5000 FE across
two separately wired networks to a Tesla coil; the finite alternator and both
networks were empty before and after restart. All 70 Additions tests and strict
Clippy passed. Base daf5b376, server 750e9769b49a, port 25610, seed 20261126,
log `run/ca-adjacent-connectors-v1/scenario.log`. Additions SHA-256
`5585eb92864db234c89b1cd0c6509e3f82af6fe057614e02805e31b80be72f16`;
Create SHA-256 `02b97b0e049a3f94ad0ea0a40463b7a4bfef001405e9edbd7a76583b39b47eae`.
No new states. Foreign-provider extraction and forced-crash durability remain
separate evidence requirements.

Mechanical crafting: all four released patterns now have survival-style
acceptance coverage in `ws4-createaddition-mechanical-crafting.txt`. Native
crafter grids accepted the exact ingredients with their motors stopped; every
input was retained after restart. At 128 RPM each grid delivered exactly one
alternator, electric motor, electric pump or Tesla coil into its output barrel.
All four outputs and counts survived a second restart. Base ef736470, server
750e9769b49a, port 25610, seed 20261126; log
`run/ca-mechanical-crafting-v1/scenario.log`. Create SHA-256
`00edccd1ed406ae6cdee43110c6c4f047841587f73cd9f9e0b64691a6165731e`;
Additions SHA-256
`1435e5aaabfedc2bee054b1cecfdeade18d990f1a429c66e7baafb5fda00bcbdb4`.
No new states or gameplay code needed. The original recipes already matched
Create's current mechanical crafting runtime.

The candidate real-client fixture
`tests/client/createaddition-mechanical-crafting.txt` follows the exact
four native grids, with 41 actual survival insertions, per-slot ID and
inventory-debit assertions, two restarts, fixed-camera grid/merging
captures, and exact output count and localized name in each actual
barrel menu. Its v2 launch reached client graphics initialization but
exceeded the extended 600-second readiness deadline (BLOCKED at start,
692 NOT_RUN); no gameplay or visual verdict. Retained #2044 artifacts;
report and logs `cache/ca-render-final/evidence/mechanical-crafting-client-v2/`,
run `60a033250a5b9a1581f49fcce4f4dd75/run-000001a24658c61e-aebda5824ac94df0a044c5e1e2d67193`.
Retry after client startup contention clears; do not infer a pass from
the earlier headless regression.

Vanilla cake filling: restored the exact release recipe and mapped the
common milk tag to Create's internal minecraft:milk fluid identity.
The full-package survival scenario `ws4-createaddition-cake-filling.txt`
drained one milk bucket, returned its empty bucket, retained 1000 mB and
the baked base across restart with the pump stopped, then consumed exactly
1000 mB to produce one vanilla cake. The cake and empty tanks survived
a second restart. Server 690f7e68c198, port 25610, seed 20261126,
log `run/ca-cake-filling-v1/scenario.log`. Create SHA-256
`00edccd1ed406ae6cdee43110c6c4f047841587f73cd9f9e0b64691a6165731e`;
Additions SHA-256
`caf34bb794f75e7a1a142de207e9e2f5ce5fdaa5286f8e3499322673dc812772`.
No new states; chocolate and honey cakes still need native block behavior.

Accumulator multi-placement: native held-block placement extends the outer
vertical layer of a formed accumulator, checking replaceability and stack
count first; failed placements do not debit items. Scenario
`ws4-createaddition-accumulator-multiplace.txt` V3 verifies collision
rejection, 8M -> 16M -> 24M FE capacity, exactly four items spent on
each extension, insufficient-stock single-block fallback and conservation
of 7,500,000 FE through two restarts. V1/V2 misread the uninitialized
single-block capacity and the host's terminal execute-unless-data response;
V3 separately verifies the block and absence of a controller. All 71 tests
and strict Clippy passed. Server 690f7e68c198, port 25610, seed 20261126;
log `run/ca-accumulator-multiplace-v3/scenario.log`. Create SHA-256
`00edccd1ed406ae6cdee43110c6c4f047841587f73cd9f9e0b64691a6165731e`;
Additions SHA-256
`52759218f6ee4419369de477a5c73bd52914efa0535c1444ac37651e86cc064c`.
No new states. Native placement emits individual placement sounds; exact
batch sound suppression and connected textures remain client parity gaps.

Seed oil, biomass and bioethanol: restored all ten released processing
recipes (seed-oil compacting, eight heated biomass mixes and bioethanol
mixing), their exact Additions plant/item/fluid tags, and the common crop
and seed tag hierarchy from the release's NeoForge 21.1.248 dependency.
`ws4-createaddition-biofuel-processing.txt` V2 passes the actual native
press/basin/pump/mixer/burner chain: two wheat seeds produce 200 mB oil;
all oil persists and transfers after restart; unheated biomass mixing
rejects the recipe, then heated mixing consumes two honeycomb and all
200 mB to make two biomass. The player withdraws those two actual items
and reinserts them with sugar and cinder flour to produce 125 mB
bioethanol. After restart a pipe delivers it to the liquid burner,
which consumes 100 mB and becomes superheated, with 25 mB retained
through another restart. V1 issued pump commands before kinetic entities
loaded and used a bot inventory assertion that only recognizes vanilla
IDs; V2 awaits the exact motor and pump coordinates and uses native
inventory checks. Server 690f7e68c198, seed 20261126, port 25610.
Log `run/ca-biofuel-processing-v2/scenario.log`; Create SHA-256
`00edccd1ed406ae6cdee43110c6c4f047841587f73cd9f9e0b64691a6165731e`;
Additions SHA-256
`081c2fd91c5ae0d40c27068bcc188922a1fe7a10f26c116a3cebca01cee4c470`.
No new block states. Native
source/flowing world-fluid registration and custom bucket interactions
still require #406.

Full recipe variant acceptance: `ws4-createaddition-biomass-variants.txt`
V1 processed two seeds of each of the five common seed families (wheat,
beetroot, melon, pumpkin and torchflower), exactly 200 mB per family.
All 1000 mB persisted across restart and transferred to the mixer. All
eight biomass ingredient families passed independently (wheat, dandelion,
honeycomb, oak leaves, apple, vine, oak sapling and sticks) with the release
input counts and exactly 100 mB per output. Eight biomass and the remaining
200 mB survived a second restart. Same artifacts, engine, seed and port
as the full biofuel chain above. Log `run/ca-biomass-variants-v1/scenario.log`.

Generic item FE charging: the release checks the held stack's energy
capability before recipe matching. SDK #516 resolves optional providers by
canonical item namespace. Tesla and the electrum amulet now simulate and
propose transfers through that provider, preserve item identity/count, and
commit only accepted FE. Fresh/restart `ws4-createaddition-wireless-charge.txt`
passed with Create, Additions and Refined Storage: grid 50 -> 450 -> 1000 FE,
monitor 50 -> 1000 FE, exact 1 FE remainder in both coils, unchanged creative
grid/1000 FE coil, preserved markers, and offhand amulet charging the mainhand
grid from 950 to 1000 FE. All persisted through the second restart. Base
62902475, server 690f7e68c198, port 25610, seed 20261126; log
`run/ca-wireless-charge-v1/scenario.log`. Create SHA-256
`2748a112d8f8fb4b99a3e8d39a2fb50da2fc927ba3c44109ace3d9d7114cb538`;
Additions SHA-256
`a32ddaf0064e712295592bf58a4ece1cb64df4701e5a7308a40bfca90584d9b0`;
Refined Storage SHA-256
`0dbf491e1d8b3772c4798189e4b34de2416c049a3dc9202e52697835b1e91856`.
All 72 Additions tests and the full workspace gate passed. No new states.
Standalone capacitor (depot and belt), amulet (both hands and non-held
exclusion), and recipe (two-item conversion, transient restart progress and
belt delivery) regressions all passed without Refined Storage installed.
Logs `run/ca-generic-charge-tesla-capacitor-v1/scenario.log`,
`run/ca-generic-charge-electrum-amulet-v1/scenario.log`,
`run/ca-generic-charge-tesla-recipes-v1/scenario.log`.
Cross-entity crash atomicity and real-client battery presentation remain open.

External Tesla sequenced assembly: the released ChargingRecipe implements
IAssemblyRecipe and Tesla.find checks matching assembly stages before ordinary
recipes. Declare createaddition:charging with Create's existing recipe-only
service, read energy and max_charge_rate from the stage, and re-query its
authoritative output at completion. The reservation includes stage metadata,
input components, recipe generation and machine incarnation; a stale result
cannot commit the final debit. The original accumulator resets on process
restart while the item's actual assembly step persists. The synthetic
datapack fixture in `ws4-createaddition-charging-assembly.txt` exercises
two stages on a shared transitional item: 1000 FE produces step 1, 500 FE
partial payment resets on restart, 2000 FE produces two diamonds with
exactly 1 FE left, and a second restart preserves both outputs and FE.
The stage takes priority over the released gold-nugget charging recipe.
Base f5db1e15, server 690f7e68c198, port 25610, seed 20261126.
Create SHA-256 `633024cf09aeab1a58f7aa6a8634fedf6209056ba8a9894e2dcd0193f4a1239d`;
Additions SHA-256 `0feafc797ed898da796aa325cbe8b43eca3ae6290170cd05738e31eeefd6c635`;
Refined Storage SHA-256 `83a11be61afd239e66f3c7a41e9326233ba3e43861603142a9e630f26dca7bee`.
Log `run/ca-charging-assembly-v1/scenario.log`. All 74 Additions tests,
strict Clippy and full workspace gate passed. No new states or host ABI
changes. The released Additions archive contains no built-in sequenced
assembly using charging, so the fixture is a test-only datapack.
The same packages also passed standalone Tesla recipe, capacitor and
wireless charging regressions on 690f7e68c198. The complete assembly fixture
passed again on the exact f5db1e15 shared engine e8c79b994504, including both
restarts (log `run/ca-charging-assembly-exact-base-v2/scenario.log`).
Actual client assembly presentation remains pending.

Material parity: the released barbed wire uses COBWEB with strength(4.0)
and requires a correct tool. Register that explicit physics override for
all wet/dry states, retaining the existing state carriers. The portable
energy interface and liquid burner inherit Create's soft-metal material;
use the gold-block template independently of their rendering/light states.
Restore the released map colors for electrum (terracotta yellow), biomass
pellet block (green), and the liquid burner (gray). Fresh/restart
`ws4-createaddition-material-physics.txt` verified server-side hardness and
blast resistance: dry and wet wire 4/4; portable interface, burner and
electrum 3/6; biomass pellet block 0.5/2.5. A separate survival scenario,
`ws4-createaddition-barbed-wire-mining.txt`, verified that a wooden shovel
breaks wire without drops while an iron pickaxe yields exactly one wire,
which survives restart. V1 left a delayed break pending before switching
tools, contaminating the drop count; V2 uses a dry elevated platform and
haste for the wrong-tool break, verifies removal before changing tools, and
separates the two targets. Log `run/ca-barbed-wire-mining-v2/scenario.log`.
Map colors still need client checks beyond these numeric assertions.
Base b1b2e5a3, engine 917b8e6f54a1, port 25610, seed 20261126.
Create SHA-256 `1bcbcd7918e4c938ba9facf6c92787729538cacf959f53b6498ee3dc7945bd9a`;
Additions SHA-256 `58ccb3bec3ea457c23fb606555ba11215beb89ae600a217cdc7c0ccf21562f22`.
Log `run/ca-material-physics-v1/scenario.log`. All 74 Additions tests
and strict Clippy passed, as did the full workspace gate. No new states.
After rebase onto 049275c8 (including identified stationary energy #526),
both physics and harvest scenarios passed again on engine 917b8e6f54a1.
Logs `run/ca-material-physics-rebased-v3/scenario.log` and
`run/ca-barbed-wire-mining-rebased-v3/scenario.log`.
Create SHA-256 `f60d79e11b6ea7bb2c174bd9715ae6d5e62ecb2533963c86da17d1c63f4d84af`;
Additions SHA-256 `1d630a0546a45c150cfae404cf006bf4d63722183ad65108a50de9575e0bdbce`.

Charging refresh: the merged generic charging and external assembly
scenarios both passed on the subsequent 917b8e6f54a1 engine; logs
`run/ca-charging-assembly-current-engine-v2/scenario.log` and
`run/ca-wireless-charge-current-engine-v2/scenario.log`.

Cross-owner wire settlement: active pull and push now invoke the shared
stationary FE settlement service outside the Additions graph lock. Preserve
the push demand accounting and direct local connector transfers. A finite
New Age energiser delivers all 5000 FE through two distinct Additions graphs
and a New Age copper link into a Tesla coil, with zero FE left in the source
or either graph, including after restart. The pre-fix package stalls with
20 FE in each source buffer (`run/ca-foreign-wire-baseline-v1/scenario.log`).
The mounted-store fixture also verifies that two dock aliases quote only
1500 FE in total, debit exactly 1500 from a 5000 FE source, and disassemble
to one full 2000000 FE accumulator after restart. Base ebd25c06, shared
server 3ee0ee25c315, port 25610, seed 20261126. Fresh/restart logs
`run/ca-foreign-wire-route-rebased-v1/scenario.log` and
`run/ca-mounted-energy-quote-rebased-v1/scenario.log`. Create SHA-256
`25dec0bbea6e79d41c3279ebedf7b7b35aee0be2adf3436834706bf20c390897`;
Additions SHA-256 `f7ec4b33050db90b1bcd403f705fd5c03da65de2b878ff2c255c7023af3b1674`;
New Age SHA-256 `6c72211b6d9573325c0bb3c0d996f73821d187ae600d0c52fc7f2467d05383e9`.
All 74 Additions tests and the full workspace gate passed. No new states.
Foreign active pull requires an owner settlement extractor; New Age carbon
brushes currently push with their own reservation but do not register one
(requested on #68). Real-client wire presentation and cross-save crash
atomicity remain separate acceptance requirements.

Machine common configuration: the native startup reads the release's
general, electric_motor, electric_pump, alternator and rolling_mill keys from
`config/createaddition/createaddition-common.toml`, seeds released defaults,
and validates the original ranges. Servo storage and rate share motor
settings. Fresh/restart `ws4-createaddition-machine-config.txt` uses a
non-default fixture: 1200 FE motor capacity, 240 FE/t at -64 RPM, 2048 SU
capacity and 256 SU mill load, four copper rods, 900 FE alternator capacity,
and 320 FE pump capacity with 30/45 FE/t at 32/48 RPM. An attempted pump
setting of 64 is rejected; the saved 48 RPM survives restart. V1 incorrectly
expected full storage after consumption; corrected V2 and rebased V1 pass.
Base 01ebfa1e, shared server 2cbfa99f1f73, seed 20261126, port 25610;
log `run/ca-machine-config-rebased-v1/scenario.log`. Create SHA-256
`8d35c079cd23ee92436a7548059255ed3a59cfeda72346947f6e5a9c8b0b2347`;
Additions SHA-256 `488aee118c96462ce3fd3184738360ffbb5c558e4969867e96deb081d785328b`.
75 Additions tests and the full rebased root gate passed. No added states.
The remaining common/client configuration categories and graphical controls
are separate work; this does not claim live hot reload.

Charging and item configuration: startup uses the released Tesla and misc
keys (transfer/recipe charging limits, capacity, discharge FE/range/damage/
effect duration/interval, capacitor limits, amulet settings, sandpaper uses,
barbed-wire damage), plus the server-side Tesla/amulet audio toggle. Create's
handheld and deployer polishing read the actual item's max-damage component
rather than a fixed addon durability. Zero Tesla interval is treated as one
tick instead of reproducing the Java modulo-by-zero exception; amulet
request arithmetic saturates rather than wrapping. No client ambience claim.
Non-default `ws4-createaddition-charge-config.txt` V2 passes 1800/10000 FE
storage limits, 4000 FE nugget conversion with 1 FE remaining, restart
conservation, disabled amulet and audio, and a 750 FE discharge. V1 failed
to discharge a previously energized coil; V2 isolates a new coil, and the
default armor scenario separately verifies the existing coil after restart.
Default handheld and deployer polishing, Tesla armor/discharge, capacitor
transport and recipe scenarios all passed V2. The first default handheld
fixture queried the result too early; V2 waits for the exact item count.
Artifacts (base a4006d47, shared engine 96b4f83b2224): Create
`E5530FF4DC6CEE612F8C78C887E19244C86E8A6A0FAA962E2644F55E5CFAFC3D`,
Additions `91441E9AFE986953BAF1FA02335C6354E15642B79F9EB17FC1BA15B107C3DC61`.
Logs `run/ca-charge-config-v2/scenario.log` and
`run/ca-charge-default-*-v2/scenario.log`, seed 20261126, port 25610.
Configured eight-use polishing `ws4-createaddition-configured-polishing.txt`
passed real handheld and deployer use, damage 6 -> 7, max_damage 8, final
break, and deployer restart persistence (`run/ca-configured-polishing-v1/scenario.log`,
same artifacts and engine). The latest shared engine was still compiling,
so the verified prior shared engine was used for this scenario. 77 Additions
tests and full workspace gate passed on base 7459621b. No new states.
Client visuals, barbed-wire movement and the remaining
common configuration categories stay open.

Recipe acquisition: restored 25 unconditional advancement JSON definitions
from the exact 1.7.2 jar, each with its original criteria and existing recipe
reward. The 26th definition is conditional on ComputerCraft, which is not
present; it and its recipe remain excluded. Fresh/restart
`ws4-createaddition-recipe-advancements.txt` V2 passed all 25 using real item
pickups, without command-granted criteria. This verifies at least one source
criterion per advancement; datapack-only tag acquisition is now covered by
the follow-up scenario below (#543). Base 7f826cab, shared engine 2cbfa99f1f73, port 25610, seed 20261126.
Create SHA-256 `0a1888456d4dbbd41ec00ff1e05fb720b289ae3030e0266741d782b03690811d`;
Additions SHA-256 `a0d99a7b6aa6112a94d81ff0d70486997bbe1b11ab3dde9f4c017ef1942d874e`.
Log `run/ca-recipe-advancements-rebased-v2/scenario.log`. Full rebased
workspace gate passed; no runtime state changes.

Food and wire movement: #589's native food, block-item defaults and
stuck-movement interfaces enable both flavored cakes (seven states each),
the released 57,600-tick biomass pellet block fuel and barbed wire's
0.25/0.05/0.25 movement multiplier. Both cakes grant three food points
with a 0.3 saturation modifier, award the cake-slice statistic, reject
full hunger, and retain inherited candle and comparator behavior.
Fresh/restart scenarios verify all seven chocolate bites, a honey bite,
14/12/2 comparator outputs, full-hunger refusal, red candle conversion,
support removal, and fuel persistence. Both flavored filling recipes reject
499 mB and consume 500 of 501 mB after restart (seeded spout tanks);
the honey fluid tag is copied from the required Create 6.0.10 release.
Milk filling and biomass pellet/smoker regressions passed. Barbed movement
v2 shows a falling item slowed versus a control both fresh and restarted,
and a moving pig loses two health points. The first movement fixture used
a stationary NoAI pig; the revised fixture supplies motion.
Base ac9a35da, server 3c624f9697de, seed 20261126, port 25610.
Create SHA-256 BC7536DB0BCDDBB9320699B22BC976F6394B6C6D945DC88209678AD3FCC28C75;
Additions SHA-256 9E5E4BB55027F2D19AA080AE1E8FC50BBFFBBD8A02641F797A57B74C8DF9A568.
Logs `run/ca-food-*-rebased-v1/scenario.log` and
`run/ca-barbed-movement-v2/scenario.log`. 89 focused tests and the
full gated workspace check passed. 378/400 states. Synchronous survival
rejection and exact support geometry require #389; potato cannon and
real-client behavior remain separate acceptance requirements.

Support loss: loaded air (including cave/void air) now removes unsupported
connectors when face checks are enabled, and removes unsupported relays even
when connector checks are disabled. Disconnect before destroying the old block
entity, preserving one connector and four copper wires on a linked support
break. Fresh/restart support-loss v2 and default-ignore v1 passed (server
3c624f9697de, port 25610, seed 20261126); v1 exposed the missing wire refund.
Additions SHA-256 964A6DC6588B5AD7DDC9422408AA0D99BEDF766F496C3A61B4C49866BDF9B2E3.
Exact partial-block support geometry and synchronous survival remain #389.
The wrench regression v3 preserves and verifies an empty spool in a separate
slot before pickup, but both filled-spool exchanges fail: host transactions
reject staged hand use (#273). Raw-wire, creative, shears and graph-cleanup
assertions pass. The failure is recorded, not counted as acceptance.

Conditional electrum: restored the exact 1.7.2 heated gold/silver mixing
recipe and the original buckets and upright-on-belt tags. The generic
mixer excludes recipes with an empty ingredient tag, so the published
nonempty-silver condition is effective without an unconditional recipe.
The test-only silver provider uses an iron ingot as a tagged surrogate;
the production pack does not tag iron as silver. Fresh/restart v1 tests
verify cold refusal, two electrum ingots after heating, exact input
consumption and saved output; without a provider, both inputs remain
unchanged even under heat and across restart. Logs:
`run/ca-electrum-tag-v1/scenario.log` and
`run/ca-electrum-no-silver-v1/scenario.log`.
Create SHA-256 01FE88D2DCA5B850A92248D914A5304CAF72735F1581B9B20ED4D5B6D1892872;
Additions SHA-256 9BA42CE5F7C9627D71708C7FF750EA8E8736C7C185E0C41161883F1CD7D70B98.
The two bucket IDs still await #406; generic belt orientation was requested
on #70. Optional external-mod recipes remain excluded until their providers
exist. No additional runtime states.

Accumulator Display Board: the external source selects the released wide pixel
layout for progress and numeric layout for percentages. A powered 2x2 board
shows 25%, a six-glyph progress bar, and the editable FE label; after restart
the labeled bar retains its layout and fills exactly three glyphs at 8 MFE.
The same scenario verifies 100% and 8.0Mfe output. The fresh/restart wire
wrench regression on the #614 host also passes both formerly rejected disjoint
slot spool exchanges (connector and relay), the four-raw-wire fallback,
creative removal, shears, mode cycling and graph cleanup.
Source 780e99c0 on b021d1d7; shared server 59a1a266d0fb (Pumpkin 2e828612),
SHA-256 B57319E5CE9DC7EAC3DD1E7C90D06D398D67F54E5982A7CEA6BCD5A2FD4F61C6.
Create SHA-256 DC2ADED92A09C33F46BC697FE4CF84E68543805B8AF3E06F78A5CB00A5678326;
Additions SHA-256 24EFF5099C2DA81DCF4EF7A0F75EE9095262952E2286AF9322C074F1CC3E9FBA.
Logs `run/ca-board-main-v1/scenario.log` and
`run/ca-wrench-host273-v1/scenario.log`, port 25610, seed 20261126.
Actual flap rendering and spool pickup presentation remain client checks.

Accumulator sign Display Link: `tests/client/createaddition-accumulator-display.txt`
passed 188/188 actual-client steps on the compatible #2044 artifacts. Real
survival binding and placement on a non-controller member consumes one link.
The actual configuration dialog selects percentage, stored, capacity,
remaining and progress modes. Exact sign output is 25%, 2.0Mfe, 8.0Mfe,
6.0Mfe and two filled/eight shaded glyphs; the sentinel on row two is
preserved. After restart the saved bar mode updates to five filled/five
shaded glyphs at 4 MFE. All seven screenshots inspected; correct text and
bar glyphs, continuous floor, textured accumulator, but generic dialog
labels are clipped (#71). Server SHA-256
`BC49111FEA7B9C43706E3A7A2721E3677C105B00FB395D8F7389F952B4204DDF`,
Create `15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A`,
Additions `524A36B229695FF46CCF8E10737F68005EDE722002B0F68BC56F397A575C8536`,
harness `7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1`,
companion `CA2516FEB7DEFABA3BA8F9D62E180ADD830E2FB98334A324153FB5B2B9059EF1`.
Report and seven captures `cache/ca-render-final/evidence/accumulator-display-v1/`;
run `bf2873198e186470d63e1589d13ad795/run-000001a245569c10-f83cce84f8704000902ee13b34c936b4`.
Powered-board v1 passed 76 steps including actual binding, power, selection,
and numeric NBT assertions, but camera teleport centered integer X at 2.5
and timed out waiting for X=2. The corrected v2 was blocked by the shared
client slot before startup. No flap-rendering acceptance is inferred.

Wire administration: the release's level-2 `/cca_wires stats`, `verify` and
`rebuild` commands are registered. The loaded graph is rebuilt from live
block entities and preserves the original network-anchor buffers; an unreadable
node or missing buffer anchor refuses the rebuild. The restart scenario reports
two saved unverified nodes before their chunk loads, queues both, rejects the
rebuild without losing either node, and rebuilds their single network after
the player rejoins. The finite passive transfer regression still delivers
exactly 5000 FE with empty source and buffers, including restart. The unit
regression preserves both 37/63 FE buffers and rejects an unknown partner.
The released asynchronous no-ticket saved-chunk verifier and rebuild of
unloaded nodes require #626; the commands report that limit explicitly.
Source tree 9262795c7494db56f716dc1b023a933c95c54727 on 4513ea8b, server
9ed3306abfcb (SHA-256 A3E24787896EB9FBEF381A216CF64178797857A40CB3BA0270BB4D4D0B7F2A27).
Create SHA-256 07EC3AF13F2E670674431FFD81E15655048C09441A9FAAD567EC0CBC41216B62;
Additions SHA-256 7A13AA261300092322A2959D7C3C6AAE7ED9C450E568C65CB6BE1CDC3F925ADA.
Logs `run/ca-wire-admin-v2/scenario.log` and
`run/ca-wire-admin-passive-v1/scenario.log`, port 25610, seed 20261126.
90 focused tests and strict Clippy passed. No added states.

Liquid burner fueling audio: match the release's bucket-empty, blaze-shoot
and heat-transition blaze-ambient events, with source volume/pitch ranges.
Successful solid, liquid and creative refuel commits emit feedback; rejected
operations do not. Refueling heat is tracked before the ordinary expiry step.
Fresh/restart `ws4-createaddition-liquid-burner.txt` verifies both coal sounds,
creative cake shoot and nonconsumption, bucket-empty followed by both refuel
sounds, saved creative seething and 400 mB lava retained at kindled heat.
Base 24d2e773, shared server 9ed3306abfcb, port 25610, seed 20261126.
Create SHA-256 07EC3AF13F2E670674431FFD81E15655048C09441A9FAAD567EC0CBC41216B62;
Additions SHA-256 C5FF59C546A007FD4F468B1EAB9F0533D91F51A7709BF480AE2651064085F57F.
Log `run/ca-burner-audio-v1/scenario.log`. The 90 focused tests and strict
Clippy passed. Client ambience, particles and exact playback remain checks;
mechanical arm and train schedule providers are tracked by #629 and #630.

Accumulator threshold observable: the released 0..100 integer percentage
reads the live multiblock controller through any member cell, truncating the
Java float result. The shared Create service exposes plain percentage text.
Fresh/restart `ws4-createaddition-accumulator-threshold.txt` passed on an
8,000,000 FE 2x2 accumulator: 25% initial reading, Nixie Fill Level Percent,
wrench thresholds 100%/64%, powered at 100%, still powered at 75% after
restart, and unpowered at 64%. The exact action-bar text was also verified.
Base 7823e56ea, shared server e6d9a52e2b2c, port 25610, seed 20261126.
Create SHA-256 8AEDABB0CCB0F781A518409E487230467D6DC54A21B387E01EEDBBA20D42AA59;
Additions SHA-256 70CFDACEF9D11647EB5628CCD505DA3DC64387FDFD38376064DCEDB1A9FBF0C5.
Log `run/ca-threshold-v1/scenario.log`. Full workspace gate passed; no new
states.

Real-client `tests/client/createaddition-accumulator-threshold.txt` passed
113/113 steps on retained #2044 artifacts. Actual survival Display Link
binding, fill-percent selection, and wrench adjustment from 64% to 65%
passed. The switch powers at 100%, stays powered at 75% after reconnect,
and clears at 65%; the saved Nixie text updates at every tested level.
The inspected wrench frame visibly reads "25% / 100% | On at 100%, off
at 65%". Both Nixie frames, however, show only an empty cube outline
despite correct text and zero render diagnostics; Nixie geometry/glyph
rendering remains open under #71. This is functional, not visual acceptance.
Server SHA-256 BC49111FEA7B9C43706E3A7A2721E3677C105B00FB395D8F7389F952B4204DDF;
Create 15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A;
Additions 524A36B229695FF46CCF8E10737F68005EDE722002B0F68BC56F397A575C8536;
harness 7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1.
Report and all three inspected captures:
`cache/ca-render-final/evidence/accumulator-threshold-v1/`; run
`9b15219b0cdf8a42bd2473101bbbe258/run-000001a245cdd2c0-74ff8510f7314081807e44ac6ba06536`.

Liquid burner goggles: exact release interaction is reusable decoration,
not a consumed item. Fresh/restart `ws4-createaddition-liquid-goggles.txt`
V3 passed application to two burners with one held pair, repeated use,
retention across restart, empty-hand removal without an item drop and a
second restart preserving both independent flags. Idle `blaze=none` becomes
smouldering on tick, matching the released heat update. V2 had incorrectly
expected the initial none state to persist; V3 corrects that assertion.
Shared server 469daebc1c1d, port 25610, seed 20261126, same Create/Additions
package hashes as the threshold scenario above. Log
`run/ca-liquid-goggles-v3/scenario.log`. Actual decorated head rendering and
the separate shared goggles tooltip remain client/provider checks (#563).

Tag-based advancement regression after #543: actual pickup of native iron
wire unlocked barbed wire; after `/reload`, copper wire unlocked copper
spools without unlocking gold spools, Create copper sheet unlocked both
capacitor recipes, and copper rod unlocked the connector. The five positive
advancements and the negative gold-spool assertion survived restart. Fresh
`ws4-createaddition-tag-advancements.txt` V1 passed on shared server
469daebc1c1d, same packages, port and seed as above. Log
`run/ca-tag-advancements-v1/scenario.log`. No registry or ABI changes.

Liquid burner stationary visual projection: use the released inert, idle,
active, super and super-active head partials, small/normal goggles and liquid
hat. The hat is the exact jar geometry translated by 8 units in X/Z for the
item-display pivot. Active pose uses the released basin/fluid-tank condition;
head, hat and goggles are derived from live block state/NBT, never saved as
entities. Discrete pose changes update existing displays; removal/unload
clears them. Fresh/restart `ws4-createaddition-liquid-burner-visuals.txt` V1
passes two independent burners, five head selections, small/normal goggles,
two hats, restart without duplicate parts and complete removal across a
second restart. All eight item definitions, referenced models and required
hat/goggles/head textures are present in the generated resource pack.
Source base 56fac48ae, shared server 708ecbb610b4, port 25610, seed 20261126.
Create SHA-256 0CCC20A6F2C029FE3DF8F2B42FD82813B7DE948B39DB5CED4155098C7A062F81;
Additions SHA-256 0F43326AB2B9CF96EF0C7FC5B59890C6BDA13ECC020E7C1937FF3219B8C3C1AC.
Log `run/ca-burner-visual-v1/scenario.log`. Full workspace gate passed before
packaging. Real-client yaw, placement and texture fidelity, viewer-local
head tracking, bobbing, flame/rod effects and the original OBJ cage remain
unverified or incomplete. No added block states.
Fresh/restart regressions on the same packages: goggles, ordinary burner,
fluid pipes, mixer/boiler heat and configured 2,000 mB capacity all pass.
The first heat run attempted the RPM command before the motor BE existed;
the scenario now waits for it and confirms 64 RPM. The first capacity run
omitted the required config fixture; the corrected run seeds it before
startup. Logs `run/ca-visual-regression-*-v1/scenario.log` (goggles, burner,
pipes) and `run/ca-visual-regression-*-v2/scenario.log` (heat, config).

Stationary liquid burner rods: Create 6.0.10's exact `blaze_rods_small.obj`
and `blaze_rods_large.obj` are four axis-aligned cuboids each; converted all
48 faces to native model elements with the source flipped-V UV rectangles
and rotations. Superheated variants inherit the geometry and use the release
`blaze_super` texture instead of `blaze_active`. The two transient displays
use the renderer's +1/8 and -3/16 offsets, active +0.175 displacement and
sinusoidal 1/64-block bob. A deterministic position phase substitutes for
Java's local entity hash; active pose changes remain discrete, not the
original lerped transition. Fresh/restart visual scenario V2 passed both
normal and superheated groups, measured small-rod Y 100.61683597 and
100.63266486 during animation, cooled and reheated after restart, and removed
all parts without duplication through a second restart. Pack audit confirmed
the four item definitions, geometry, inherited models and both textures.
Base f688e050, shared server 1239af46ea86, port 25610, seed 20261126.
Create SHA-256 C683DA2EEDDC5172E37FBE3905E01D75872DA16D1F87D48696D98742BEF128B8;
Additions SHA-256 F7EC19E9B897A9BC189B8747F3C8A289E7C7767A9779A537EB99FB885AD4C355.
Pack SHA-1 2C80312EE51AC40EBD118DA5077BA2F6CD972D6E;
log `run/ca-burner-rods-v1/scenario.log`. Full workspace gate passed before
packaging. Exact client brightness, interpolation, performance, head tracking,
flame and cage remain unverified or incomplete. No new block states.

Liquid burner effects: the head, hat and goggles now share the released
sinusoidal head offset, amplitude 1/16 when inert and 1/64 when heated.
The stationary projection still uses a position-derived phase and discrete
active pose instead of the original client-local angle/chaser. Ambient
emission uses the release 1/3 smoke chance and 1/2 heated flame chance,
normal/soul selection, collision-dependent radial offset and upward motion.
The 20-particle burst is emitted after successful solid/creative refueling
or a fluid refuel heat transition. Native directional particle packets are
sent only to viewers within 32 blocks; this is a bounded server projection
of client-local effects, not identical Java RNG or client particle settings.
Two unit tests cover burst geometry, counts, heat gating, probabilities,
collision motion and viewer distance. Fresh/restart visual V3 passed head
Y 100.44327001 and 100.55787390 plus the existing rod/decoration lifecycle;
the ordinary solid/liquid/creative fuel scenario also passed. At this
checkpoint actual packet receipt/count/velocity and rendered particles were
pending #923 and client acceptance, respectively.
Base 743b32607, shared server 1239af46ea86, port 25610, seed 20261126.
Create SHA-256 AC7FE5DFE8E6C991CF4BA26F11626DCFD660EC9F87349B0B886A1AE13A4899F1;
Additions SHA-256 184E128738EAC19DC1DEDDEEC799A412A08646C5F7CB1DDB8B9D436EF8B526B9.
Logs `run/ca-burner-particles-v1/scenario.log` and
`run/ca-burner-particles-fuel-v1/scenario.log`. Full workspace gate passed.
64 loaded idle burners with one nearby bot, same engine/Create artifact:
prior Additions F7EC19E9...4C355 versus new artifact, CPU over 5 s 5.02% ->
7.28% (32 logical cores), RSS 558.4 -> 554.9 MB. Two 200-tick sprints
reported 24.48/40.26 ms -> 23.80/35.92 ms per tick (40.85/24.84 ->
42.02/27.84 TPS). Both samples below 50 ms; parallel builds were uncontrolled,
so this is a local regression check, not a definitive performance comparison.
Logs `run/ca-burner-perf-{before,after}-v1/scenario.log`, fixture
`tests/scenarios/ws4-createaddition-burner-effects-perf.txt` (baseline uses
the previous Additions artifact with the same Create artifact). No new states.

With the #923 packet observer, `ws4-createaddition-burner-particles.txt`
passed fresh and after restart on shared server `63e5c645faa7`, port 25610,
seed 20261126. Coal refueling emitted exactly 20 count-zero flame packets
within the released burst radius, distinguished from empty-above ambient
flame by the motion tolerance. The nearby bot received 4 ambient flame and
4 smoke packets before restart, 23 flame and 11 smoke after restart; the
bot 40 blocks away received zero of either. The observations establish
packet delivery, not rendered particles or the exact Java client RNG.
Create SHA-256 `DB2F4B5E04CF6455D4087FC34C04C7F219A6FD9E47E90FE5F5DFED824624EFD3`;
Additions SHA-256 `93CDE252A3B9C48B4329BCA7AF1313F45B9380EDBB1B7BCB4C05BFDC9644CBB4`;
server SHA-256 `E2323ED6341DE8C0F0DBF8257638B4BDD43DAE61CB8F1336E844CFBFFEB60A5D`;
bot SHA-256 `3C001C9B7A38F21080151950E71C78CFF3FBCC66B954032084AC82DC17B491D1`.
Log `run/ca-burner-packets-v1/scenario.log`. No implementation, ABI or
state changes; client appearance remains open.

V2 extended the same scenario on the same artifacts and passed both
restarts: 3 smouldering smoke packets and zero flame, 20 normal burst
packets, 10 ambient flames and 4 smoke before restart, 22 flames and
11 smoke afterward. The creative cake then emitted exactly 20 soul
burst packets and 34 ambient soul flames; obstructing the space above
the burner yielded 26 slow soul flames, zero fast soul flames and zero
normal flames. After a second restart there were 33 slow soul flames
and zero normal flames. Distant viewer checks still passed. Log
`run/ca-burner-packets-v2/scenario.log`. The full root workspace gate
passed on base `1d9f09a3d` (no Rust source changes).

Rolling mill stationary upper shaft: the release `RollingMillVisual` uses a
second shaft raised four pixels and driven at the negative signed speed of
the primary shaft. The native transient item display uses that offset and
opposite phase advance on either horizontal axis, rebuilding on load and
removing on replacement/unload. Two unit tests cover phase and axis rotation.
Fresh/restart `ws4-createaddition-rolling-visuals.txt` passed: exactly two
upper shafts, Y=100.75, the initial X/Z-axis quaternions, rotation under +64
and -64 RPM inputs, two displays restored after restart and count 1 then 0
after removing both mills. The generated pack contains the upper-shaft item
definition and referenced Create shaft model. This verifies server display
state, not graphical fidelity or client-local interpolation (#926); released
processing particles still require full-stack particle support (#923).
Base 539591660, implementation e5cfa7753, shared server 63386bef0035,
port 25610, seed 20261126.
Create SHA-256 442E6F2D3D522B691592067E97E6B87C380EB3B9E1ACEA7AEC071D4987C5CD48;
Additions SHA-256 60AD1E9CC3FFC4F3319138E1A6511DD74D303AD5E48B8FB6B91E9B338D8AF3AF.
Pack SHA-1 A3606950B8FFEAEB254EC4F4E17881567DF5041B;
log `run/ca-rolling-visual-v1/scenario.log`. Full root workspace gate passed
before debug packaging. No new states (378/400).

Shared liquid burner fluid capability: the released NeoForge
`LiquidBlazeBurnerBlockEntity.registerCapability` returns the same
`SmartFluidTank` for every direction. Publish the native burner as an
ID-only `moddedmc:fluid_handlers` provider, sharing the existing TankContent
with Create pipes and fuel consumption. Simulation is read-only; committed
transfers guard the exact entity preimage and reject a different fluid.
Component-bearing fluids are declined rather than stripped (v1 limitation);
native custom fluid registration remains #406.

Fresh/restart `ws4-createaddition-shared-fluid-handler.txt` v2 passed using
a separately linked fixture through the host service: simulated 650 mB
insertion left the tank empty, committed insertion accepted 650, simulated
300 extraction left it unchanged, lava rejected, 700 mB insertion accepted
only 350, all six faces accessed the same tank, invalid face and air
rejected. Restart retained 1000 mB; extraction of 650 then 350 emptied
the tank, confirmed again after a second restart. Create's pipe query
reported the identical balance. V1 could not exercise the provider because
Sophisticated Backpacks failed registration (#1010); no Backpack
interoperability claim. Server 9472eefc4bf8, seed 20261126, port 25610.
Create SHA-256 9E389034D035DCF0E70F244471D68856519B2FCFE1DD8DD48523627BA0883FCF;
Additions SHA-256 84D3366DE733EDB160739CA7B48BAC33DAEE5A5E8D7D568EE72DC8C68C63E625;
fixture SHA-256 ACEFAF37C661B624DDD9878BB8BCFFADD93BC2C074923B8490F5921ABE4732FB.
Log `run/ca-shared-fluid-v2/scenario.log`. No new states (378/400).

Mechanical Arm liquid burner: all 20 released directional/heat states
register deposit-only points through Create's shared arm service. The exact
1.7.2 CAArmInteractions point quotes without overflow and consumes one
accepted item, preserving remaining stack components and returning containers.
The 1.7.2 burner bytecode uses the legacy special/regular fuel tags; the
6.0.10 release JAR ships only the superheated data map, not the legacy tag.
Do not substitute data-map behavior for this add-on's tag lookup.
Fresh/restart `ws4-createaddition-arm-burner.txt` v2 passed: creative cake
untouched, one of three marked coal accepted without overflow, two marked
coal retained and recovered after restart, untagged blaze cake rejected,
test-only tag hot reload enabled seething, one lava bucket returned in the
claw and 400 mB retained across a second restart. V1 failed the untagged
cake expectation; v2 corrects the fixture rather than changing release logic.
Shared server 1c2f4dc72915, port 25610, seed 20261126.
Create SHA-256 DA9A81D8824518B288F5618E625678AC9B03FAF6C101486A1E751054C6F56438;
Additions SHA-256 636BFF09FFEC4E5E1DEA8800056FA61C710A90EEA209D1C5F979B8C1AD8A2FEC.
Log `run/ca-arm-burner-v2/scenario.log`. No new states (378/400).
Arbitrary item-fluid capability drain/replacement remains #406; stock-client
point highlighting and claw motion remain visual checks.

The arm regression also passed v3 with Create's bidirectional arm integration
(#1041) and shared server `2b78066c1a3b`; Create SHA-256
`F317E34EC9FABC2D781F0671EA6B7407D68820BA6ABC7D700D85A8E95EED391F`,
Additions SHA-256 `7C76B88545EF86BCF02A24C8BA200EFD209A5804CF5A0B0A743929DA0A8B1DF4`.
Log `run/ca-arm-burner-v3/scenario.log`. Final workspace gate passed at
`1e58aa50d`, merged #1056 (`37d687c4`). The native extra liquid burner block
item is tracked by #1042; released `asItem()` aliases Create's ordinary blaze
burner, and there is no released standalone burner item definition.

Current data inventory: comparing every released data path directly with the
1.7.2 jar gives 154/154 recipe files, 62/62 tags, 20/20 loot tables and 26/26
recipe advancements. This restores the 17 optional Immersive Engineering,
JEED, Mekanism and Tinkers' Construct recipes plus the ComputerCraft-gated
Digital Adapter recipe; all retain their released `neoforge:mod_loaded`
conditions. The Digital Adapter advancement also retains its release
condition, recipe criterion and unlock reward. All 53 released common
configuration keys are represented in the startup TOML; ClientConfig and
ServerConfig are empty in the source. These are source/data coverage counts
only; optional serializer execution and real-client acceptance remain separate.

Tagged solid-fuel crafting remainders: the exact 1.7.2 `tryInsert` bytecode
calls `ItemStack.hasCraftingRemainingItem` and `getCraftingRemainingItem`
after successful fuel acceptance, independently of whether a furnace burn
time or legacy Create tag supplied the recipe. Previously hand-fed tagged
non-furnace fuel lost this remainder. Share the fuel lookup and crafting
remainder API between hand and arm, retaining their distinct overflow rules.
Test-only tags designate water bucket as special fuel and milk bucket as
regular fuel (neither is a production liquid-burning recipe). Baseline
`ca-burner-remainders-baseline` reproduced both heat changes but returned air
instead of the bucket. Corrected fresh/restart `ca-burner-remainders-v1`
returned exactly one bucket for each and persisted fuel levels 2/1 and the
bucket after restart. The ordinary hand-fueling regression also passed.
Source `d70f7234b`, shared server `2f2200d8af27`, port 25610, seed 20261126.
Create SHA-256 `029E2B5EDC842E975FDC9841F9D7630309D3AF81118424B7E367AB4E5590390D`;
Additions SHA-256 `F2EA4BCC4DBB142A743859676A4EBF99C91B35E90ECF8CCD279C2A382B229C91`.
Logs `run/ca-burner-remainders-baseline/scenario.log`,
`run/ca-burner-remainders-v1/scenario.log` and
`run/ca-burner-remainders-manual-regression/scenario.log`. Full workspace gate
passed before packaging. No new states.

The arm regression on those same packages passed as well, including exact
residual stack components, reload of the special tag and lava bucket return
across two restarts (`run/ca-burner-remainders-arm-regression/scenario.log`).

Release loot execution: `ws4-createaddition-release-loot.txt` passed all 20
released block loot tables through `loot give ... mine` with a diamond
pickaxe. The 17 ordinary self-drops each yielded exactly one, both cake
tables yielded zero, and the liquid burner yielded exactly one Create
blaze burner and one straw, never itself. All 19 positive item identities
and the three negative checks persisted across restart. Same packages and
server as the tagged fuel regression; log `run/ca-release-loot-v1/scenario.log`.
This tests registered loot execution and inventory persistence, not actual
mining duration, explosion probability or every tool enchantment.

Ordinary recipe acceptance: `ws4-createaddition-ordinary-crafting.txt`
passed every unconditional released ordinary crafting recipe (14 shaped,
10 shapeless), using actual survival crafting-table clicks rather than
granting the output. Exact output counts and consumption of each ingredient
were checked, with the last output in each group of six retained across four
restarts. The Immersive Engineering fabric sail and ComputerCraft digital
adapter recipes are dependency-gated exclusions. The test uses representative
registered ingredients for tag slots, not every possible member of each tag.
Same Create/Additions packages and shared server as the preceding loot test;
log `run/ca-ordinary-crafting-v1/scenario.log`. No new states.

Standalone Tesla charging acceptance: all 52 unconditional released recipes
passed simultaneously on separate depots/coils: 18 Create roof deoxidations,
27 vanilla copper deoxidations, six electrum conversions and Channeling I.
Each coil was seeded with exactly the released FE cost; each returned one
correct output and zero remaining energy, including the enchanted book's
stored enchantment. All output IDs/counts, energy balances and the book
enchantment persisted across restart. The fixture increases only coil
capacity to 1000000 FE to admit the released expensive recipes; rates are
unchanged. The conditional AE2 certus recipe is not exercised. Same packages
and shared server as the preceding loot test; log
`run/ca-all-charging-v1/scenario.log`. This checks cost, result and persistence,
not exact processing latency or graphical feedback. No new states.

Remaining ordinary Create processing: `ws4-createaddition-processing-recipes.txt`
passed on the same packages and shared server. Native presses produced one
electrum sheet and one zinc sheet from their ingots; the basin press consumed
one egg, two sugar and one dough for one cake base. A driven mixer consumed
cobblestone, cinder flour and exactly 25 mB from a seeded 50 mB lava tank
to produce one netherrack. All four outputs and the residual 25 mB persisted
on restart. Log `run/ca-processing-recipes-v1/scenario.log`.
The lava fixture tests recipe execution rather than fluid acquisition.
No production changes or new states.

Crushing override variants: fresh/restart
`ws4-createaddition-crushing-variants.txt` passed three independent native
crusher stations, each with a blocked depot and 64 inputs: raw ochrum,
cut ochrum (recycling tag), and cut tuff (recycling tag). The observed
electrum nugget counts were 12, 13 and 7 respectively. Both ochrum
stations also produced raw crushed gold and gold nuggets; the cut tuff
station produced flint and gold, copper, zinc and iron nuggets. The
complete observed inventories were identical after restart. Same previously
packaged Create/Additions artifacts and server as the release-loot test;
log `run/ca-crushing-variants-v1/scenario.log`, port 25610, seed 20261126.
Together with the earlier diamond and tuff scenario this samples all five
active crushing recipes. These samples establish output identities and
restart retention, not probability distributions or Java-oracle parity.
No production changes or new states.

Redstone relay energy acceptance: fresh `ws4-createaddition-relay.txt`
verified a finite 5000 FE alternator, two independent wire networks, a
north-facing horizontal relay with separate input/output ports, and a Tesla
sink. The wrong-side north redstone block left the relay off and the sink
at zero, including after restart. East-side power enabled transfer of all
5000 FE, leaving the producer and both network buffers empty. A second
restart preserved the powered relay, both connections and sink energy;
removing power switched the relay off without changing that balance.
V1 failed three empty-sink checks because an untouched coil lacks the saved
energy field; v2 seeded zero explicitly and passed. V3 passed again with
fresh gated dev packages from `7ea35afb4`, shared server
`254d7c75c032`, port 25610, seed 20261126.
Create SHA-256 `51852D304380E47B2070FE3603CBF75EDF081F8C23167EEF0DE0CE6852928E08`;
Additions SHA-256 `741F4832D6C842D42A04A32C374920B76D8A999A27BB86A002C13BD134199F42`.
Logs `run/ca-relay-v{1,2,3}/scenario.log`. The additional wall-mounted
`ws4-createaddition-relay-wall.txt` scenario passed on the same fresh
artifacts: east-side power was ignored, power above delivered exactly
5000 FE with empty source/buffers, and power below remained effective
after restart. Both links and the sink balance persisted. Log
`run/ca-relay-wall-v1/scenario.log`. Full workspace gate passed before
packaging. No new states; exact two-tick timing, unloaded relay verification
and real-client presentation are not established by these scenarios.

Original Java relay oracle: the same console fixture
`tests/oracle/createaddition-relay.txt` passed all eight settled-state
probes on the original Create 6.0.10 and Additions 1.7.2 Java server
(Minecraft 1.21.1, NeoForge 21.1.248, Java 21.0.5), and on the native
26.3 server with the preceding fresh packages and shared server
`254d7c75c032`. Both froze and stepped four ticks per transition.
Horizontal and wall-mounted direction gating and settled powered state
agree. This is a console comparison, not a full harness run or a
tick-exact latency/FE/visual comparison. The existing shared NeoForge
21.1.219 oracle rejected Additions because it requires 21.1.248 or newer;
the corrected installation is isolated under ignored cache.
Installer SHA-1 `E818014B2EF9CDAA76DC9FEDDDAF17F46ADE8FCE`;
Create release SHA-1 `0E97E49837BED766E6F28A4C95B04885D6ACC353`;
Additions release SHA-512 as recorded above.
Logs `run/ca-oracle-relay-v2/scenario.log` and
`run/ca-native-relay-probe-v1/scenario.log`. No runtime changes.

Relay scheduled transitions: the exact 1.7.2 bytecode schedules a two-tick
neighbor update and turns an unpowered relay on unconditionally when that
scheduled tick fires. Native v1 differed at four of eight timing probes:
content callbacks continued during freeze, and a short pulse cancelled the
pending transition. Use the persisted world game clock, schedule only on
neighbor changes or new placement, retain the first pending deadline, and
store it in the saved wire graph across unload/restart. The original Java
server and rebuilt native server pass the same strict
`tests/oracle/createaddition-relay-timing.txt`: frozen waits, rising/falling
edge after two stepped ticks, one-tick pulse latch and neighbor-triggered
reset. Both also pass `tests/oracle/createaddition-relay-restart.txt`:
a pending rising edge with its input already removed fires after restart
and stays powered. Unit tests cover the transition truth table and saved
deadline retention/removal. General host simulation during freeze is
tracked separately by #1104; this change corrects relay state transitions
only, not tick-exact FE graph timing or client rendering.
Native artifacts from base `ca125a35d`, server `254d7c75c032`, port 25610,
seed 20261126. Create SHA-256
`9653CB57AF0994D752B0959ABB518131868A3F8187F4234DE1DA49F87157403B`;
Additions SHA-256
`26AAB9E25AB8A3553CF1DCA52BA0B40826B6AF450D53FA34418DB5298E29C2FC`.
Logs `run/ca-oracle-relay-timing-v2/scenario.log`,
`run/ca-native-relay-timing-v3/scenario.log`,
`run/ca-oracle-relay-restart-v1/scenario.log` and
`run/ca-native-relay-restart-v1/scenario.log`. Both ordinary horizontal
and wall-mounted energy regressions passed on these same artifacts:
5000 FE delivered, empty producer/buffers and two restarts per fixture.
Logs `run/ca-relay-v4/scenario.log` and
`run/ca-relay-wall-v2/scenario.log`. Full workspace gate passed before
packaging. No new states.

Original Java loot oracle: `tests/oracle/createaddition-loot.txt` passes
the same frozen-console fixture on NeoForge 21.1.248 / Create 6.0.10 /
Additions 1.7.2 and native 26.3. All 20 block loot tables execute with a
diamond pickaxe: 17 self-drops each produce exactly one matching item
entity, two cakes produce none, and the liquid burner produces exactly
two distinct entities (one Create blaze burner and one straw).
The native artifact hashes are those of the relay scheduler above, with
shared server `254d7c75c032`. Logs `run/ca-oracle-loot-v1/scenario.log`
and `run/ca-native-loot-v1/scenario.log`. This checks released loot
identity and count, not mining duration or every tool/enchantment.
Earlier native fresh/restart inventory acceptance remains recorded above.

Itemless liquid burner: the exact 1.7.2 registration has no `.item()` and
`LiquidBlazeBurnerBlock.asItem()` returns `create:blaze_burner`. Use the
merged #1042 registration extension with the explicit alias, requiring it
at mod startup. The independent fixture's op 6 probes the live host
`Content::block_item`, and the scenario also checks rejected direct give,
straw conversion, restart and the original two-item loot. Both DLLs built
through the gated dev packers. Cached shared server `63e5c645faa7` refuses
to start Additions with `missing required interface
moddedmc:content.set_block_itemless version 1`; thus the scenario failed
and the unknown-item output alone is not evidence of correct registration.
Log `run/ca-burner-itemless-v1/scenario.log`; await a new shared server
with #1042 before repeating. No extra states.

V2 passed on the newly available shared server `79c598a9e29a` (SHA-256
`EBD11278406BEC1537614FD0E611AB3AD0514DFE6B3B568D48F95A49FE870C38`).
Fresh gated development packages from `bc184e6e6`: Additions
`18A7973435492EBE0EB50AFDA18C216F84AD60D49A36A330DA8521C691B9059B`,
fixture `6E10CFA03E578C5A9DA4E6A712ABFC1F4DD063C8E3B662B423312F7C75B14100`;
unchanged Create package `DB2F4B5E04CF6455D4087FC34C04C7F219A6FD9E47E90FE5F5DFED824624EFD3`.
Both boots reject direct item grants, the survival straw conversion consumes
one straw, the fixture resolves the exact ordinary burner alias before and
after restart, and the release loot produces one burner and one straw.
Log `run/ca-burner-itemless-v2/scenario.log`. Actual creative inventory and
pick-block presentation still require real-client evidence.
The rebased root workspace gate passed (`check: passed` on `cfa729af7`).
`tests/client/createaddition-burner-itemless.txt` exercises the actual
creative pick key and exact ordinary burner inventory count before/after
restart. Its first attempt returned BLOCKED (graphical client slot occupied)
before any steps ran. Report `target/client-runs/c9d5eab72d08ba3dc0507cb909c11e14/run-000001a23d29da68-b002170b53f243479075a9f6f609c5e8/report.json`.
After the graphical slot became free, the next attempt reached server startup
but blocked on #1258 (`expected 0 (0+0), observed 1`); client never launched.
Report `target/client-runs/c9d5eab72d08ba3dc0507cb909c11e14/run-000001a23d2c5d24-334e0854c57a49e3b63628fd281e82cb/report.json`.
Reproduction posted to #1258; no unchanged retry. Full-stack native item
particle support for the rolling mill is tracked separately by #1263.

After #1258 landed, the updated shared harness (SHA-256
`A543039D2E464BCAAEEE82EE0AADD5A742847683D572A48F7C99BD71C9E59827`)
and server `4b37bb0e192b` (SHA-256
`5578FF1084440D8B5BBD75F43938C6FE88F2AF6B7A21949C00E4B1D60FF94D61`)
joined and loaded the full prior Create/Additions packages above. The
real pick key selected exactly one ordinary blaze burner on the first boot;
the inspected screenshot shows the named burner in the hotbar and a dark
liquid burner cage with smoke. After reconnect the camera still targeted the
correct block, but the pick returned no item. The report is
`target/client-runs/0fd907ae9dbe9d77293280a9a457d45b/run-000001a23dcd3376-68ce892fb58945db9904083abcaa26b8/report.json`.
The generated server configuration has `save_player_data = false`,
`default_gamemode = "Survival"` and `force_gamemode = false`, and no player
save exists. Thus the fixture's initial explicit creative-mode change is
not a valid setup for the second boot. The corrected fixture declares
`properties gamemode=creative`, asserts that mode on both joins, and retains
both exact item-count assertions with screenshots on both boots. The
corrected run passed all 35 steps on those same packages and harness/server:
creative mode, exact one ordinary burner from the real pick key, and
terrain-ready screenshots on both boots. Both inspected screenshots show
the named ordinary Blaze Burner in the hotbar and held item. The dark cage,
opening underneath and purple texture visible after restart are separate
rendering defects, not item-identity failures. Visual cage/texture parity
remains #1173 and PRs #1254/#1260. Report
`target/client-runs/c9d5eab72d08ba3dc0507cb909c11e14/run-000001a23dd5a3b8-47f79356f1044c3bb2c5b3470d67f6ef/report.json`.

Fresh gated dev rebuild on rebased `6aa8b5df0` also passed the complete
headless itemless fresh/restart scenario on server `4b37bb0e192b`, port
25610, seed 20261126. Create SHA-256
`CF2A66E30F7B42BD764586547E367CDEFCFBAAE0F49F8527146FB0CF1F0D83F8`;
Additions `CBB9DEFC8CC87BE72FF0F13F97275F5783C2B61D72E0C8745787EB70AFF306A5`;
fixture `915F7EB111BEFEA96A4EB74E0390478553659E07264F6D72B9B0093D7138CC32`.
Log `run/ca-burner-itemless-v3/scenario.log`. The root workspace gate
passed; cached Create asset packaging required removing exactly the two
factory panel animated texture entries now provided by tracked resources.

Electric motor threshold oracle: `tests/oracle/createaddition-motor-energy.txt`
passed on original NeoForge 21.1.248 / Create 6.0.10 / Additions 1.7.2.
At 32 RPM, 120 FE never starts the shaft; 121 FE starts on the first
stepped tick, continues for two more, and stops on the fourth. Both shafts
remain stopped after restart. Log `run/ca-oracle-motor-energy-v2/scenario.log`.
The native counterpart `ws4-createaddition-motor-energy.txt` uses an
independent DLL to inject FE via the stationary energy service and read
the connected shaft through Create's public kinetic service. Simulation
leaves the balance unchanged; the same four-tick sequence passes with
balances 121, 61, 1, 0 FE and the other motor retains 120 FE after restart.
Native v2 omitted the fixture DLL; v3 proved live motor timing but exposed
the one-tick lag of saved shaft NBT (Create's flush precedes the add-on's
tick). V4 measures the live connected shaft rather than its cached save
and passes every assertion. The saved-NBT and display flush timing is not
claimed to match Java. No production changes or new states.
Native packages from `9c1f3a5f4` (Create/Additions source unchanged from
their gated builds on `93625489a`), shared server `ffe2dafc9c4c`, port
25610, seed 20261126. Create SHA-256
`4C9993789458306E683AEF88B4D63FAF3F76D1103E76200CFEAAC755B45939D4`;
Additions `497D678C0563886EA7C4326AD1C79BA53BA8EE0C737ACDE90A2F0E0C8734D6FC`;
fixture `845101473A7221850AECF6499A667CF694712CEDAA59E4F92A5DB35EC875DE21`;
server `9D5C775EBFB4D65B8BC35AB27658915C97C52D762A68334950BE1BFFAFFC2304`.
Logs `run/ca-native-motor-energy-v{2,3,4}/scenario.log`.

Electric pump threshold oracle: `tests/oracle/createaddition-pump-energy.txt`
passes on original NeoForge 21.1.248 / Create 6.0.10 / Additions 1.7.2.
At the default 32 RPM, 14 FE remains idle and 15 FE activates the pump
and is consumed on the same tick. The pump stops on the next tick.
Redstone inhibits activation without consuming the injected 30 FE,
including across restart; removing redstone runs two ticks and then stops.
The native counterpart `ws4-createaddition-pump-energy.txt` passes the same
sequence and additionally verifies read-only simulated FE reception and
32/0 RPM through the native machine query. It reuses the independent
stationary FE fixture from the motor oracle.
Both runs used fresh worlds, port 25610 and seed 20261126. Native v1 reused
the previously gated motor-oracle packages and shared server
`ffe2dafc9c4c` (hashes above); pump machine, electricity and stationary
service source are unchanged. Original jars SHA-256: Create
`EF87FE5709F1BA1F5B8BB20A2925B5AFB4669E178FD6D8BF10C167759EEFE37A`,
Additions `71E9C3AC39089E72C1E47A129A44E41EB55EFC9534EECFDEAD8DA8FB64313414`.
Logs: `run/ca-oracle-pump-energy-v1/scenario.log` and
`run/ca-native-pump-energy-v1/scenario.log`. No production or state
allocation changes; this establishes the energy/activation sequence,
not the pump's graphical animation or the timing of fluid transfer.
Native v2 repeated the complete sequence on newly gated development
packages built from `2c0e35552`, using shared server `4b37bb0e192b`.
Create SHA-256 `A16EF433537952D93177A2385AB2126474DBFEF22CD2178643073D2D7028C134`;
Additions `B36BE27ABED472F37CC9A058D92F93CDB07189D25986D346A3FC7BC789A9B1D0`;
server `5578FF1084440D8B5BBD75F43938C6FE88F2AF6B7A21949C00E4B1D60FF94D61`;
same independent FE fixture hash as v1. All assertions passed
(`run/ca-native-pump-energy-v2/scenario.log`). The full workspace gate
also printed `check: passed` on the rebased `2c0e35552` head.

Alternator signed-speed oracle: `tests/oracle/createaddition-alternator-energy.txt`
passes on NeoForge 21.1.248 / Create 6.0.10 / Additions 1.7.2 (jar hashes above).
At either +16 or -16 RPM the released alternator produces and transfers 22 FE
per live tick to an adjacent redstone-inhibited electric pump. Two ticks give
44 FE, five more give 154 FE, and removing the drive stops generation. Both
receivers retain exactly 154 FE after restart. The Java `tick step` probe
initially produced zero because Create masks live kinetic speed while frozen;
`tick sprint` temporarily unfreezes and advances one extra game tick in this
release. The final scenario independently checks elapsed game time with a
scoreboard, rather than trusting the requested sprint length.
Native counterpart `ws4-createaddition-alternator-energy.txt` passed with 2
then 5 stepped ticks. Its initial attempt set source RPM before registration;
the corrected setup registers and stops the motors before placing machines,
checks zero starting balances, then drives both directions. Artifacts reused
from the freshly gated pump v2 build (`2c0e35552`, shared server `4b37bb0e192b`,
Create/Additions/server SHA-256 above); the relevant mod sources are unchanged
on the new base `c3be1fff7`. Port 25610, seed 20261126, fresh worlds and restart.
Logs `run/ca-oracle-alternator-energy-v4/scenario.log` and
`run/ca-native-alternator-energy-v3/scenario.log`. No production or state
allocation changes. This verifies running output, not frozen-world semantic
parity or client animation.

Electric pump item rendering: the released 1.7.2 item model contains four
unresolved `#missing` collar end faces, all strictly inside the housing
or end caps. The port registers a separate model retaining every other
released face, UV, texture and display transform. This avoids overwriting
the original asset when packaging. The isolated real-client scenario
`tests/client/createaddition-electric-pump-model.txt` passed 19/19 steps
on freshly gated development packages from base `8e10d4e55` and the
merged #1384 server (SHA-256 `0B4D51ABFC3C054CE88954B52A863DDE7BB429462EA748108A05610B062E2887`).
Create SHA-256 `EB508786A09338BFA8D62E05BB53A0CAEEDA87FE811184A8F49A2DD097B3E70E`;
Additions `A6B9B256054B3D672F76923A6F26A49728CE4F62B2A9BAE57C88ED6001153465`.
Report `cache/ca-render-final/report-pump-v1.json`, run
`93208799df78f27bce12bbcd967f60b9/run-000001a23e5fb3b6-c33fe14eca2b4880992b8148d094b766`.
Both inspected screenshots show the textured pump in hand and in the
hotbar; the renderer reported zero missing/failed asset warnings or errors.
No additional block states or gameplay changes.

Liquid burner cage: the exact Create 6.0.10 `blaze_cage.obj` SHA-256
`EE15560BE369D21289943A051F67ADBAFCD58E2FEAF12EE5DC235464437D48F5`
converts to 38 planar elements with original rectangular faces, winding,
UVs and cardinal/45-degree rotations. The released burner blockstate uses
the same cage for all 20 states; no extra states or persistent entities.
`generate_burner_cage.py --check` reproduces the model. Full workspace gate
and `ws4-createaddition-liquid-burner-visuals.txt` fresh/two-restart pass.
The generated pack SHA-1 `c309afa9f8d1efb7bae110222bdcba841e3f2158`
contains all 20 cage display definitions, the converted JSON and both exact
Create texture byte streams. Create package SHA-256
`DB2F4B5E04CF6455D4087FC34C04C7F219A6FD9E47E90FE5F5DFED824624EFD3`;
Additions SHA-256 `3BA580185C0655FBB883B1D7EC4BF053F48D04BB71020E5B390A368C7B4B7AA4`;
shared server `63e5c645faa7`. Log `run/ca-cage-regression-v1/scenario.log`.

Real-client `createaddition-liquid-burner.txt` first attempted run blocked
on the occupied shared graphical slot; after release, all three cage IDs
and inert/idle heads resolved with valid particle sprites. `super_active`
failed (source model lacks particle), and the inspected terrain-ready
1280x720 screenshot showed actual cage geometry, normal/soul flames and
smoke, magenta hats and floor gaps. The hat's three entity-texture IDs are
missing from the block atlas. Report and screenshot under
`target/client-runs/2097f9b89c1de54fe48f8738e7dead7c43f5e4f4a375e31b214c07c50da2f9a0/run-000000000000000000001796319517483800500-b6a80846575e40f5a61d70279cd3d2fc/`.
The remaining probes, particle assertions and client restart were not run.
Reported exact diagnostics to #1173 comment 7386892455. Full visual parity,
flame mesh and viewer-local head tracking remain open.

After #1384 and #1487, the fresh cage packages from `2388697fb` passed
all 46 real-client scenario steps, including all cage, head and rod model
probes, normal/soul/smoke particles, resource-pack reload, restart and
zero render diagnostics. Create SHA-256
`EB660540B1D3EFC9DE88B962B4C1AE6CE8134A92FCC9394646945C2162BD31B9`;
Additions `2528C0D01F46649E2DA19BA77E91530718E3E500229B3A055631A1703A959EEF`;
server `0B4D51ABFC3C054CE88954B52A863DDE7BB429462EA748108A05610B062E2887`.
Report `cache/ca-render-final/report-cage-v2.json`, run
`2097f9b89c1de54fe48f8738e7dead7c/run-000001a23e66a92a-7b296912e8c4422bbfaa13ab3e7c0305`.
All three inspected screenshots show textured cages and colored heads;
small gaps remain underneath the shared carrier (#1370). Scrolling flame
geometry and viewer-local head tracking remain separate acceptance work.

Rotating machinery real-client regression: `createaddition-rotating-machinery.txt`
passed all 44 steps in `cache/ca-render-final/report-machines-v4.json` on the
same Create/Additions and server artifacts as cage v2 above. Companion SHA-256
`B025220BF53C5B8558FBCEB23B5876BE216E3B6CD70CA7C2225440E87474F9AC`.
Both mill axes resolve the upper shaft model and change rendered rotation
before and after restart; the render diagnostic list is empty. Run directory
`b53020810fba877552f6969c0fac3f9b/run-000001a23e91f7f0-de4eb27736aa4c80bc400b227882e47d`.
All three framebuffer screenshots were inspected: the four Additions machine
bodies appear as black partial silhouettes, with gaps in the floor, while
the Create creative motors are visible. The model-ID and rotation assertions
therefore do not establish appearance parity. Keep the machine visual check
open; the generic dark overflow presentation is tracked by #1472 and
the carrier shape problem by #1370.

Copper wire real-client regression: `createaddition-wire-link.txt` passed
all 51 steps on the same package/server hashes above. Actual survival
use selects the first connector, links the second, returns one empty spool,
and emits the linking sound. The wire model and graph persist after restart;
removing the endpoint removes all matching wire displays. Report
`cache/ca-render-final/report-wire-v1.json`, run
`90ef67f36d89cc9af6603bf4f3f38d89/run-000001a23ea2549b-92fea2a0042d4fc5b4ea9764f52e43d4`.
All four screenshots show the expected sagging copper wire after linking
and restart and its absence after removal. Connectors remain dark, the
floor underneath is occluded, and the wire ends visibly float above the
connector bodies. Renderer diagnostics are empty; visual attachment and
lighting parity remain open (#1472, #1370). No additional block states.

Cake bite models: `createaddition-cake-models.txt` passes 62/62 steps on
the same retained cage v2 artifacts, including all fourteen model IDs
before and after restart and zero render diagnostics. Report
`cache/ca-render-final/report-cake-v3.json`, run
`da6bc2ccb90b3e7af936148005656cbb/run-000001a23ea98a98-d2e67c81d4144fba80b732c49c05cff6`.
Both inspected screenshots show textured chocolate and honey cakes with
all seven distinct slice widths; floor holes remain under the overflow
carriers (#1472, #1370). Spout presentation remains a separate check.

Real-client `createaddition-cake-eating.txt` v1 passes 78/78 steps using the
retained held-wire package set: Create `69377232A9DDCCAEA66E1D5B39B92AAC274D3DD178C1028964716B422823CC90`,
Additions `A871639B771E7BE6ABAB6C9C8C9304992092815639F826F4EB02FD4ED0AFCFC6`,
server `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`.

Report `cache/ca-render-final/report-cake-eating-v1.json`, run
`b319fef1566587e62db9a36cdd766a7d/run-000001a23f4f7610-ddc6125a48804c228f1493f0ec0756c2`.
Actual survival placement, full-hunger rejection, hunger 0 -> 3 -> 6, first
bite saturation 1.8000001f, candle consumption and all three block states
after restart passed. All four screenshots inspected: HUD hunger updates,
vanilla red candle cake appears correctly; flavored cakes are dark before
restart and textured after restart, with floor gaps and oversized selection
outlines (#1472, #1370). Zero render diagnostics is not visual parity.
No new states. The full seven-bite/comparator/support-removal checks remain
in `ws4-createaddition-cakes.txt`.

Contraption wire settlement (#606): Create's `create:contraption_hooks` v1
now drives the four native wire-node block types. Convert right-handed Create
quarter turns into the release's `NodeRotation` convention, rotate relative
`nodes` offsets, preserve the connector mode/variant and relay state, and
observe the restored block entities only after the body is settled. Legacy
absolute coordinates are migrated on loaded observation; a still-unmigrated
capture is rejected because the hook omits the source coordinates. No new
states (378/400). Fresh `ws4-createaddition-wire-contraption.txt` passed on
the shared `18db4d6bd2b4` server: a linked small/large connector pair moved
through a Y quarter turn, both reciprocal offsets/facings matched, the
external stationary link was pruned and the result survived restart. Log
`run/ca-wire-contraption-v1/scenario.log`, source base `726ccf042`, Create
SHA256 `94A39762EACC0AB70A2C84265F9F3FEB5A5E97AC44EA4BE121198898F5F16B8D`,
Additions `D799645CCA6EA7D968FA5E57DE5B193BA1D30A882BEE1E811635670EB7A3A6C7`,
server `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`.
Moving wire rendering, multi-axis in-game fixtures, and crash durability
remain separate acceptance work.

Isolated `createaddition-wire-contraption.txt` passes 56/56 steps on the
same freshly built packages, including real spool use, body capture,
settlement, reciprocal links after restart and no render diagnostics.
Report `cache/ca-render-final/report-wire-contraption-v1.json`, run
`d39b845e8d45c4be1382518b7c25c507/run-000001a23f09c557-70a5ecc8ae60424681d9abe9f1b6bbab`.
The four inspected screenshots show the stationary wire before capture,
only the slime body visible while mounted, and the wire restored after
settlement/restart with dark or partially occluded connectors. Moving
wire and connector geometry and exact stationary attachment remain open.

Released fluid identities: both source/flowing IDs and their single-stack
bucket items now use the shared #406 registration interface independently of
world-fluid blocks. Fresh/restart `ws4-createaddition-fluid-identities.txt`
verified source, flowing and bucket lookups for both fluids, survival use on
two liquid burners, normal/superheated transitions, empty bucket refunds,
and persisted bioethanol and heat states. No added states (378/400).
Log `run/ca-fluid-identities-v1/scenario.log`, base `6ade88e63`,
Create SHA256 `69377232A9DDCCAEA66E1D5B39B92AAC274D3DD178C1028964716B422823CC90`,
Additions `B5D48B15484A2074FF4A4EEBBFD7B7A91F1F6C77154AEA58D745A5B4115F642D`,
fixture `7A5EAEF6C53B860C5F95B0E547C7B3039EDC5956EC11268CD058BEDE7A3ACB15`,
server `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`.

Real-client `createaddition-fluid-buckets.txt` v3 passes all 25 steps using
the same packages and retained server
`0B4D51ABFC3C054CE88954B52A863DDE7BB429462EA748108A05610B062E2887`.
Report `cache/ca-render-final/report-fluid-buckets-v3.json`, run
`e5d7503acfd3829be0f51633b6201bd8/run-000001a23f2200b7-e94c4692a45a4722b6f00a0bc04aa9e7`.
Inspected all three screenshots: greenish seed oil and golden biofuel bucket
sprites and names are distinct in hand; inventory shows four unstacked buckets.
No render diagnostics. V1 stopped on a console plural mismatch; V2 blocked
on client startup during concurrent compilation; V3 used the retained
working server after the build completed. Rebased root gate printed
`check: passed` at `ddb1880db`. World placement and fluid flow are not
implemented: the two 16-level blocks would bring the state budget to 410/400.

Seed oil follow-up: native registration now uses the exact released still/flow
textures, 2000 viscosity, 1400 density, 15-tick update, two levels per step,
slope distance six, resistance 100 and no infinite source conversion. The
registered state count is 394/400 (16 new levels); bioethanol remains identity
only until its own 16 levels fit the explicit budget. The changed-package
gate passed all 102 Additions tests on base `c9267031e`. The new native
`ws4-createaddition-seed-oil-world.txt` and the existing fluid-identities
scenario both passed on fresh Additions and retained compatible Create/server
artifacts. Dispenser placement and recovery, flow levels 0/2/4/6, drainage,
nonconversion between two sources, restart, both burner bucket exchanges and
persisted heat were verified. Logs `run/ca-seed-oil-world-v1/scenario.log`
and `run/ca-seed-oil-identities-v1/scenario.log`.
The complete biofuel processing fixture also passed with the same artifacts:
200 mB seed oil, two biomass, 125 mB bioethanol, 100 mB consumed by the
liquid burner and the remaining 25 mB persisted through restart. Log
`run/ca-seed-oil-biofuel-v1/scenario.log`.
Create SHA256 `92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
Additions `044106F61ED0FFFFE7C5195CE56371C7D0442A23B5DA488ED8087A23D5FB178A`,
server `BEEBC9894B736A643E1BE718046A09F6C24EE2E390F0AE54AA22AFB31B05CC72`.
Embedded DLL matches fresh build SHA256
`BC244988B9AE29D45A9ECF1A26219556835FD7CFF626B40DAFD20CFF16FCA87F`.
Actual client `createaddition-seed-oil-world.txt` v1 passed placement with
survival input, empty bucket, exact flow levels, source and level-two model
IDs with both resolved release textures and tint, but timed out at an
unsupported elevated camera position. The corrected platform fixture v2/v3
was slot-blocked before startup. Reports
`cache/ca-render-final/report-seed-oil-world-v1.json` through `-v3.json`.
Corrected v4 passed all 50 real-client steps including restart, actual bucket
recovery and drainage, with no render diagnostics. Report
`cache/ca-render-final/report-seed-oil-world-v4.json`, run
`b302ec475763bee5be5f3b9f6b893784/run-000001a24233b0a2-e85dace30b10460094884da8673dc6bd`.
All three screenshots inspected: pale green translucent seed oil spreads,
persists and disappears after collection, and the filled bucket returns to
the hotbar. Fluid surfaces are stepped flat cuboids rather than the original
continuous sloped surface; shared renderer parity is tracked in #1907.

Held-wire preview: the release's crossed 24-section strips and seven festive
lights now use private textured mesh leases instead of dust particles. The
server fixture `ws4-createaddition-wire-preview.txt` passes private delivery
to the selected player (no observer packets), deselection/clear, no graph
mutation, saved selection after restart, linking, refunds and removal.
Log `run/ca-wire-private-v1/scenario.log`, base `cca3f2794`.
Create SHA256 `69377232A9DDCCAEA66E1D5B39B92AAC274D3DD178C1028964716B422823CC90`,
Additions `A871639B771E7BE6ABAB6C9C8C9304992092815639F826F4EB02FD4ED0AFCFC6`,
server `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`.
No additional states (378/400).

Real-client `createaddition-held-wire.txt` v5 passes 58/58 steps on those
same packages and server. Report `cache/ca-render-final/report-held-wire-v5.json`,
run `2692b46d468234171bcab6c027b66d67/run-000001a23f47414e-443d911865884756a29949b3dd167049`.
All five screenshots inspected: green preview and colored bulbs appear,
disappear on deselection, return on reselection, and are replaced by a
stationary festive link, which survives restart. Zero render diagnostics;
dark connectors, floating attachment and floor holes remain #1472/#1370.
V1 froze lease renewal between captures; V2 used live ticks and showed the
preview, but the restart inventory was empty because the harness sets
`save_player_data = false` (#1517). V3 was rejected by the scenario parser
for explicit save-all; V4's disconnect log assertion failed. V5 validates
linking before restart and world persistence afterward, while the headless
fixture retains the selected-spool persistence requirement. Exact per-frame
player interpolation and per-vertex lightmap are not provided by this lease.

Cake support: the merged #389 survival callback now rejects unsupported
placement before consuming the item and handles neighbor changes synchronously.
The load-time check is retained for pre-existing unsupported cakes. Both
`ws4-createaddition-cake-support.txt` (log `run/ca-cake-support-v1/scenario.log`)
and `createaddition-cake-support.txt` (56/56 client steps) passed on base
`0d9c7a239`, seed 12345, port 25610. Both flavors retain the held cake on
rejection, consume it when support is valid, persist across restart and
disappear when support is removed. Client report
`cache/ca-render-final/report-cake-support-v1.json`; inspected screenshot
shows both cakes, but the existing dark textures and oversized outlines
remain (#1472/#1370). No new states.
Create SHA256 `69377232A9DDCCAEA66E1D5B39B92AAC274D3DD178C1028964716B422823CC90`,
Additions `442F2504C3482B03E23E0E7326B16292033A1CBB25427F499295B6D8753DB7A6`,
server `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`.

Item-defaults and recipe acquisition client checks: on the same retained
cake-support artifacts, `createaddition-item-defaults.txt` v2 passes 128/128
steps and `createaddition-recipe-advancements.txt` v1 passes 83/83 steps.
The inventory checks prove 16+1 biomass/straw/capacitor, 1+1 amulet/sandpaper,
64+1 ingot/pellet and a repeated biomass split after restart. All eight
screenshots show the matching sprites and stacks. The recipe test starts
with locked recipes, obtains actual item entities and verifies all 25
unconditional recipe unlocks plus a pickup sound; its screenshot shows
the acquired items. Reports are
`cache/ca-render-final/report-item-defaults-v2.json` and
`cache/ca-render-final/report-recipe-advancements-v1.json`. These runs use
retained packages, not a fresh build of the latest main. Recipe persistence
is covered by the existing native restart fixture; graphical persistence
remains #1517. The fuel-menu fixture is still pending.

Fresh package follow-up: rebased `5b9e6cbd6` passed the full root workspace
gate (`check: passed`). Development packaging verified the embedded DLLs
against the freshly compiled DLL hashes. Create package SHA256
`A70A6DAD61A26C7A3D469DB33CEC779839B404CF39FC093E7656954D93D44FFC`;
Additions `86D51E9080E3C0A9F93C173412A2824C31FF917455F267086C88A5DA94439CD9`.
Server SHA256 `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`
(retained compatible server, not a newly compiled engine). The item-defaults
client run passed 128/128 steps again on these fresh packages; all eight
screenshots inspected, with the expected distinct sprites and stack splits.
Report `cache/ca-render-final/report-item-defaults-v3.json`. The native
recipe acquisition and restart scenario passed all 25 recipe criteria
(`run/ca-defaults-5b9e6cbd6-recipes/scenario.log`); the fresh graphical recipe
rerun was blocked before startup by the occupied client slot (report v2).
The pellet furnace/smoker headless fixture passed again, including exact
6400/3200 burn times, three outputs per appliance and consumed fuel after
restart (`run/ca-defaults-5b9e6cbd6-fuel/scenario.log`).

The separate graphical biomass fuel fixture remains unverified: v1 was
slot-blocked; v2 accidentally used the older server `0B4D51AB...`, which
refused Additions registration and rejected the first custom item grant.
Corrected v3/v4 use the retained compatible `28A1DC78...` server and were
slot-blocked before startup. Reports `cache/ca-render-final/report-biomass-fuel-v1.json`
through `report-biomass-fuel-v4.json`. Do not interpret v2 as a fuel defect.

Fuel v5 subsequently passed 65/65 real-client steps on the fresh packages
above and retained compatible server. Report
`cache/ca-render-final/report-biomass-fuel-v5.json`, run
`e5e98b01491577527cb7cd0a2da4398b/run-000001a2415704a1-ce409d0a244043feb0ec5d9f7e2b7fc0`.
All three screenshots were inspected: real survival menu insertion,
consumed fuel, iron/cake outputs and restart work. The smoker flame is
orange, but the furnace flame remains grey for the 57,600-tick block.
The signed-short total is -7936s; generic menu property narrowing is a
likely cause. Reported separately as #1779, pending reference comparison;
visual fuel-indicator parity is not established. Fresh recipe v3 was
again slot-blocked before startup.

Recipe acquisition v5 subsequently passed 83/83 actual client steps:
`cache/ca-render-final/report-recipe-advancements-v5.json`, run
`3d1a5c0faf0458dca11b70d26b401ee3/run-000001a241995148-ee2c1f8d981f4db3a2e7b0c3420b1789`.
Both copied server `.mmc` packages in that run match the fresh `5b9e6cbd6`
package hashes above. All 25 unconditional unlock criteria, initially locked
recipes, pickup sound (16 observed events) and zero render diagnostics passed.
The inspected `release-recipe-pickups.png` shows the acquired release items
in the real inventory and hotbar with distinct textures. Graphical player
save persistence remains #1517; the native restart fixture covers it.

Connector wrench and shears: actual survival client scenario
`createaddition-wire-wrench.txt` v1 passed 84/84 steps with the retained
`5b9e6cbd6` packages, port 25610 and seed 12345. The three-mode cycle,
model IDs 16/18/20, mode and link persistence, wrench sound, chain-break
and shear sounds (one each), four raw copper wire refund, both cleared
endpoints and link display removal without removing the connector passed.
Report `cache/ca-render-final/report-wire-wrench-v1.json`, run
`cd17cdc27edc61de116ed0f9bc02a1d3/run-000001a241a467a5-cc3f1d253c394cbca34fca1d6c6990b9`.
All four screenshots inspected: the wire survives restart and disappears
after shearing, but dark connector bodies, indistinguishable mode textures,
floating endpoints and floor holes remain (#1472/#1370). Zero render
diagnostics does not establish visual parity. Native sneak-wrench pickup
and spool exchange are covered by `ws4-createaddition-wire-wrench.txt`.
Copied run packages verified: Create SHA256
`A70A6DAD61A26C7A3D469DB33CEC779839B404CF39FC093E7656954D93D44FFC`,
Additions `86D51E9080E3C0A9F93C173412A2824C31FF917455F267086C88A5DA94439CD9`;
server `28A1DC7870578152736A4FC83D737BBF4683A915AF0ED2159B5D2FBE6B59C964`.
This run did not exercise newly added Create content on current main.

Fresh integrated follow-up v2 on `2d11c39b3` (base `fe0fab844`): the
gated dev builds and full packages succeeded after removing only the two
factory-panel texture duplicates from a copy of the cached Create overlay
(the repository now supplies both textures). Embedded DLL hashes match
the newly built DLLs. Create package SHA256
`92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`;
Additions `26682009F8E16E77B1B0E9429533AEE54FB2EA7FC5229D1133FD550B969A8884`;
shared compatible server `357c113fa37b`, SHA256
`BEEBC9894B736A643E1BE718046A09F6C24EE2E390F0AE54AA22AFB31B05CC72`.
This is a retained server, not the current-main engine tree `fe06b3fe49e7`.
All 84/84 real-client steps passed again, report
`cache/ca-render-final/report-wire-wrench-v2.json`, run
`2c3342f6b6b99f19298609ea720cc83c/run-000001a241ee56bd-fd43709c131948d98ac13b17022e3cfd`.
All four screenshots inspected: link and removal work, but mode texture
distinction, dark bodies, floating ends and floor gaps remain open.

Relay client acceptance in progress (`createaddition-relay.txt`): v1 was
slot-blocked; v2 on retained `5b9e6cbd6` packages attempted kinetics before
the motor entity existed (18 PASS); v3 waited for initial 16 RPM and linked
both actual tips, but zero energy was absent from Tesla NBT (48 PASS).
V4 on freshly built `2d11c39b3` packages, Create SHA256
`92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
Additions `26682009F8E16E77B1B0E9429533AEE54FB2EA7FC5229D1133FD550B969A8884`,
server `BEEBC9894B736A643E1BE718046A09F6C24EE2E390F0AE54AA22AFB31B05CC72`,
passed 66 steps including actual two-tip linking, zero Tesla energy while
unpowered and wrong-side rejection. Correct-side power switched the relay
on but delivered 5020 FE, not the required 5000: the early pull connector
had buffered 20 FE during alternator startup (reported input/output 20).
The inspected v4 unpowered screenshot shows two wires, dark relay and
connector bodies, floating attachment and floor holes (#1472/#1370).
V5 disables the source connector before linking and asserts 5000 FE after
both links; it passed the empty buffer precondition but failed the first
link (41 PASS, nodes=0). V6 adds explicit hotbar synchronization and first
selection NBT assertions; graphical slot occupied (112 NOT_RUN). Reports
`cache/ca-render-final/report-relay-client-v1.json` through `v6.json`.
V4 run `93342717c54f82d3dd768ba0e7dfc07f/run-000001a241f0ba7c-2dbbbea3234b47cebb7490bc2c46ea46`.
V7 on the same fresh packages and compatible retained server subsequently
passed 112/112 steps, including exact 5000 FE before enabling the source,
zero initial graph buffer and Tesla energy, both actual spool tip selections,
wrong-side rejection, exact 5000 FE delivered and zero source energy after
correct-side power, and powered state/link/energy persistence after restart.
Both relay model IDs resolve; three screenshots inspected (unpowered,
powered, restarted). They show both wires and the redstone block but dark
relay bodies, floating endpoints and missing floor faces remain open.
Report `cache/ca-render-final/report-relay-client-v7.json`, run
`635aba68be5925d1b820ab7a741a5565/run-000001a241f6f7e2-e05aaf98d52d4a489e87c255f3eefb60`.
This establishes horizontal functional client acceptance; exact visual parity
remains open.

Wall-mounted follow-up: `createaddition-wall-relay.txt` v3 passed all 122
actual-client steps. Both survival spool tip selections, wrong-side power
rejection, power above delivering exactly 5000 FE with empty producer,
persisted links and energy, power removal and subsequent power below all pass.
Model IDs 6/7 resolve the original off/on sprites. All three screenshots
inspected: both links persist, but dark bodies, floating attachment, oversized
outline and missing floor faces remain (#1472/#1370). V1/v2 were slot-blocked.
Report `cache/ca-render-final/report-wall-relay-v3.json`, run
`e93263f9c31ea881b2cdf5862945234e/run-000001a24237f252-cd7c2bf2aff144c0822a4bb8a4e665bc`.
Retained Create SHA256 `92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
Additions `26682009F8E16E77B1B0E9429533AEE54FB2EA7FC5229D1133FD550B969A8884`,
server `BEEBC9894B736A643E1BE718046A09F6C24EE2E390F0AE54AA22AFB31B05CC72`.

Player persistence follow-up: W5's verified #1517 harness built from
`ed116605e` (SHA256 `3EEB61743B1C09103AA3F4FCD4D1692D60C147045E439ED5164313D1CE5C51FD`)
supports `properties save-player-data=true`; both generated server configs
contain `save_player_data = true`. Using the same `2d11c39b3` packages and
compatible retained `357c113fa37b` server, selected festive spool persistence
passed 69/69 and recipe acquisition/persistence passed 143/143. The spool
retains selection x/z, restores its private preview, clears it on deselection
and completes the link without reselecting an endpoint, returning one spool.
All 25 recipe criteria remained unlocked after restart and the two inventory
screenshots show the same acquired items. All six screenshots inspected;
connector darkness and floor gaps remain unchanged. Reports
`cache/ca-render-final/report-selected-spool-persistence-v1.json` and
`cache/ca-render-final/report-recipe-persistence-v1.json`, runs
`e27930dd8ed2b239ad5567279476a6ba/run-000001a242090be3-d5c6bc4288bb4d679a54c2ba0e22a8a4`
and `ff7a1bd8f31ace6fe84ed7fadd15fd93/run-000001a2420b1048-c562a435027443728d4ae43b4fa589c3`.

Gold/electrum actual-client scenario `createaddition-wire-variants.txt`
v3 passed 97/97 steps on the fresh `2d11c39b3` packages and compatible
retained server recorded above. V1 linked both variants but stopped on
the empty-spool console wording (`Found 2 matching item(s)`); v2 failed
the second link after first selection (48 PASS). V3 moves the client
closer and uses live input for that click, preserving the selection and
link assertions. Both actual survival links, six model displays of each
variant, two returned empty spools, restart, four electrum wires refunded,
electrum display removal and untouched gold displays passed. Five
screenshots inspected: distinct gold/electrum colors and both links
persist; dark connectors, floor gaps, oversized outlines and floating
attachment remain #1472/#1370. Report
`cache/ca-render-final/report-wire-variants-v3.json`, run
`8d8b9a07c1073729057efb2e2da7d7be/run-000001a24204f56a-cce2671f9b0a4b20b56ecf784a04bee9`.

Cake spout client acceptance: `createaddition-cake-spout.txt` v4 passed
111/111 on retained Create package SHA256
`92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
Additions `044106F61ED0FFFFE7C5195CE56371C7D0442A23B5DA488ED8087A23D5FB178A`,
server `1E9CFC4A30CD629BA346B56160C322B89FC14274745A76854A6966FB92A71EA3`.
Both real survival depot insertions succeed; 499 mB remains unchanged,
and after restart each 501 mB tank loses exactly 500 mB to produce its
matching cake. After a second restart both cakes can be recovered by
empty-hand use, with one of each in the inventory and empty depots.
V1/v2 failed initial insertion, v3 failed pickup after restart, v4
synchronizes the empty hotbar and waits for the reconnected client.
All four frames inspected: spout bodies are dark (#1472); the active
and completed frames were misframed after reconnect, while the final
hotbar shows both flavored cake icons. Nozzle/flow presentation remains
open. V5 attempted the camera correction but the graphical slot was
occupied; the committed scenario is the tested v4. Report
`cache/ca-render-final/report-cake-spout-v4.json`; archived evidence
`cache/ca-render-final/evidence/cake-spout-v4/`.

Cake spout camera follow-up: v7 passed 114/114 with the same retained
Create/Additions/server package hashes recorded above. V6 was blocked by
the graphical slot; v7 uses its prepared three-step reconnect camera
correction. Four frames inspected: both spouts are now visible during
insufficient, active and completed states, and the recovered cake icons
are visible in the hotbar. Both spout bodies remain dark (#1472);
no nozzle motion or fluid stream is visible. Core Create spout only
registers the static block model and lacks the released renderer's
partial/animation/fluid submission; shared dependency #1960.
Report `cache/ca-render-final/report-cake-spout-v7.json`, run
`8b32e1e5a6d24231ff9f7627aba5d55c/run-000001a242c8d550-24cf3ce8c2694c20a38b5740293838e0`;
compact evidence `cache/ca-render-final/evidence/cake-spout-v7/`.
No new production changes or full visual acceptance claimed.

Tesla discharge lifecycle: on the retained seed-oil-world packages the
existing `ws4-createaddition-tesla-armor.txt` failed four checks (fresh
discharge, FE debit and exposed mob health; the post-restart health was
also wrong). The lifecycle fix retains a coil even before its entity
snapshot is ready and initializes clocks when the snapshot arrives. Scoped
rustfmt, strict Clippy and all 102 Additions unit tests passed. Fresh
Additions from the lifecycle branch (`1612d4a7f`, rebased to `b13611888`)
SHA256 `381F6E7B31B2A70D8B2DBF673BF01B08B3DA242966E14845CBCBE10B5A6B126C`;
unchanged retained Create SHA256
`92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`;
compatible retained server `eba4423bfc1c`, SHA256
`1E9CFC4A30CD629BA346B56160C322B89FC14274745A76854A6966FB92A71EA3`.
All 17 native assertions pass on those packages, including 1000 FE debited
per discharge, 20 HP protected, 17.06 then 14.119999 HP exposed, both zap
events and powered/off state. Log `run/ca-tesla-lifecycle-v1/scenario.log`.
Actual-client `createaddition-tesla-discharge.txt` v7 passes 79/79 steps
on the same packages: two exact pulses and mob health across restart,
both loud zaps, sustained little zap, both resolved models and zero render
diagnostics. V3 confirmed the fresh pulse but exposed a daylight-sensitive
fixture after restart; v6's roofed fixture confirmed both pulses but its
240-tick wait exceeded the default 10-second deadline. V7 uses the roof,
exact pre-pulse health, side redstone placement and explicit 30-second
deadline for that wait. Three inspected frames show both models and the
powered head geometry, but dark bodies, dark head and oversized outlines
remain #1472/#1370. Client event receipt does not prove exact sound volume.
Report `cache/ca-render-final/report-tesla-discharge-v7.json`, run
`5f69b50d993b620fb58a7134b9450a87/run-000001a2428851bf-ad9db96b45864f4093e8fff778789b50`;
compact evidence `cache/ca-render-final/evidence/tesla-discharge-v7/`.

Tesla capacitor depot: actual-client v3 passed all 74 steps using the same
fresh Additions and retained compatible Create/server artifacts as the
discharge scenario above. Survival insertion charges the capacitor to 1500
FE with zero coil energy, preserves its marker through restart, then charges
to 5000 FE from 4000 additional FE leaving 500 FE in the coil. Empty-hand
pickup returns exactly one capacitor with full energy and the original marker.
Both off/on model identities resolve. V2 passed 71/71 but the first screenshot
missed the coil; v3 waits for the model and uses an oblique view. Both v3
frames inspected: both coil models visible, dark body and head remain #1472.
The harness used here predates opt-in player saves, so the retained item is
on the depot during restart. Item energy tooltip and bar are not established.
Report `cache/ca-render-final/report-tesla-capacitor-v3.json`, run
`f1dd8f8debbb148dff071697458d1849/run-000001a2428f3e30-9b40ba40426a4c598769b5e6ee212959`;
compact evidence `cache/ca-render-final/evidence/tesla-capacitor-v3/`.

Liquid burner scrolling flame: the exact Create 6.0.10 `blaze_flame.obj`
(SHA-256 `002c953ad970f54518334a4be78da6a4edb38ae5f3c54e97f321b147dee511dc`)
converts to 24 quads for each of the fading, kindled and seething meshes.
The generator's check passes; the released 32x32 scrolling textures repeat
each 16x16 quadrant. Full-bright descriptors preserve source UV geometry
and heat-dependent scrolling rates. The stationary projection uses the
existing discrete basin/tank activation and facing rather than the source
viewer-local animation chaser. Fresh/two-restart
`ws4-createaddition-liquid-burner-visuals.txt` passes the kindled-to-seething
switch, removal/restoration of the machine above, restart reconstruction
and flame cleanup, with the existing head/hat/rod checks intact.
Create SHA-256 `DB2F4B5E04CF6455D4087FC34C04C7F219A6FD9E47E90FE5F5DFED824624EFD3`;
Additions SHA-256 `19B786F85F7FB06462D8A86FD0250EE1A14E8D39661985171B11AFC2533ED841`;
packed DLL SHA-256 `20AC3503A1FD276EF99B2419262A8967023859CFB986DA1B16DC2E0BCD76CD99`.
Source base `c9a237e2a`, shared server `63e5c645faa7`, port 25610,
seed 20261126. Log `run/ca-burner-flame-v1/scenario.log`.
The cached server emits the three fallback item definitions but omits the
mesh descriptors from pack `9301f1e2e4235c6c8c912ff8f1e7c9df194d6d36`;
actual geometry, UV animation, full brightness and texture sampling are
therefore not verified. Await a shared artifact with #926 and the strict
client mesh probe requested in #1259. No new block states.

Rebased follow-up at `7cd0fe167` (base `b5a45fe22`): changed-package
gate passed all 103 Additions tests, and the source generator check passed
all three descriptors. Fresh Additions package with embedded DLL hash
`614AA5CE565FE1BBD322CD8FAE654B82C7FF013BC2DBE179C328B382FC9BA867`
passed `ws4-createaddition-liquid-burner-visuals.txt` through two restarts,
including flame model switches, machine-above removal/restoration and final
cleanup. Log `run/ca-burner-flame-current-v1/scenario.log`. Retained shared
server `eba4423bfc1c` now emits all three mesh descriptors and both original
scrolling textures, verified in generated pack `444084b88f8baed75af56f2fe2f78ba0d18b93eb`.
Create SHA256 `92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
Additions `D7B8B4906F9AB8A709F63D5DDB97F0FD279E699C94C48F782D0AD7CF5DC59D40`,
server `1E9CFC4A30CD629BA346B56160C322B89FC14274745A76854A6966FB92A71EA3`,
companion `9C2957BE329638CBB2CDEA7729A3957151FA5134F26B5C8C017883A546CDBF90`,
generated pack `D597DC6DBB34C109F9B58DA689C0B96B5E062B45F6DC653D3C42040B48BE82C7`.
Framebuffer scenario `createaddition-burner-flame.txt` passed 70/70 steps:
three active heat variants, machine-above removal/restoration, restart and
all flame entities removed with the burners. Six screenshots inspected:
orange and blue burner appearance, changed frames at the same pose, and
removal/restoration visible; existing floor gaps remain. The frames also
include moving heads and ambient particles, so their changes alone cannot
prove exact UV animation or full-bright submitted geometry. Strict #1259
probe remains required before final acceptance. Report
`cache/ca-render-final/report-burner-flame-current-v1.json`, run
`4d6ae7ef0e8a002db97cfcbd063f8a03/run-000001a24248f960-de4f964ac5e2417aa5b87b2681c10ae9`.

Strict active-frame validation (same retained Create/Additions/server hashes
above, W5 #1259 probe from tested tree `2f31e6c5e`): scenario v2 passes
102/102 steps, seven positive and four absence mesh checks. Actual submitted
geometry is exactly 24 quads per heat variant; all positive observations
have one matching carrier and mesh, correct normal/superheated release
texture and packed light 15728880. Example same-UUID adjacent-client-tick
UV changes: fading [0.6540626, 0.3081253] to [0.6696876, 0.3393753];
kindled [0.8769533, 0.7539066] to [0.8968752, 0.79375035];
seething [0.12406272, 0.24812543] to [0.14750022, 0.29500043].
All three repeat after restart; kindled deactivation and final removal
show zero submitted meshes and zero carriers. Six frames inspected:
orange/blue animated burners, machine removal and restoration, restart and
empty burner positions. Shared carrier floor gaps are still visible;
viewer-local head tracking and full reference framebuffer parity remain open.
The first invocation was blocked by the W5 launcher's cache-root guard;
v2 runs from its own root with W1's isolated scenario/report/port.
Harness SHA256 `FE27026D8BF7326791C5AA9C4B0DDAE1E314DEB14D207E8E4ED207CCEE300ACF`,
companion `5C3DD5C94D2E9BE9C499A278083AE57609EC87EF179FFA093724EE34F3B770E7`,
testkit `7385D4258E33C10879A80B3B327617C5722A6366E704FCCF80E7DAAA24628994`.
Report `cache/ca-render-final/report-burner-flame-strict-v2.json`, run
`4d6ae7ef0e8a002db97cfcbd063f8a03/run-000001a242c3eefa-5dbc0106b0d245fa8560436112b4813c`;
compact evidence `cache/ca-render-final/evidence/burner-flame-strict-v2/`.
This proves the flame slice on the retained compatible artifacts; it is
not a fresh integrated build of every current main component.

Fresh Additions follow-up at `53d477994` (after the #1956 probe merge):
103/103 scoped tests passed and the newly packaged Additions ran the
two-restart burner lifecycle scenario (`run/ca-burner-flame-rebased-v1/scenario.log`,
all checks passed). The subsequent strict client v3 passed 102/102 steps,
including seven positive and four zero-count mesh assertions, restart,
correct textures, 24 quads per active mesh, packed light 15728880 and
same-UUID UV motion. The copied packages in the actual client run hash to
Create `92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`
and Additions `82B0D517637B48EA6CE4E71C144800A5432DF8DDB024D076C34AC11EAD9D9220`.
All six v3 screenshots inspected: orange and blue flames, removal and
restoration of the center machine, restart restoration and burner removal;
the known floor occlusion gaps remain visible. This is a compatible
retained Create/server run with freshly built Additions, not a new engine build.
Report `cache/ca-render-final/report-burner-flame-strict-v3.json`, run
`4d6ae7ef0e8a002db97cfcbd063f8a03/run-000001a242d207e6-a514062829674bceb8cd9d3df3736b29`;
compact evidence `cache/ca-render-final/evidence/burner-flame-strict-v3/`.
Rebased onto `4bdb21d5c` with unchanged Create/Additions, API, engine and
burner scenario sources relative to `53d477994`. No new states.

Handheld diamond grit sandpaper: `tests/client/createaddition-sandpaper.txt`
passed 60/60 actual-client steps, with saved player inventory enabled. Early
release returns one raw quartz without damage; full use converts it and
advances damage from 1022 to 1023. Restart retains the damage and one
polished quartz; the last use produces the second quartz and breaks the tool.
All three screenshots inspected: held diamond grit and raw quartz textures,
the first polished quartz in the hotbar, and an empty hand with two polished
quartz after breakage. No render diagnostics. Active polishing animation and
deployer client presentation are not proven by these still frames.
V1 stopped at the first held-use reply deadline during an 18.5-second
server tick stall. V2 adds an empty-hand input warm-up and explicit 60-second
held-use deadlines without changing the inventory assertions.
Create SHA256 `92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
Additions `82B0D517637B48EA6CE4E71C144800A5432DF8DDB024D076C34AC11EAD9D9220`,
retained compatible server `BEEBC9894B736A643E1BE718046A09F6C24EE2E390F0AE54AA22AFB31B05CC72`,
harness `FE27026D8BF7326791C5AA9C4B0DDAE1E314DEB14D207E8E4ED207CCEE300ACF`.
Report `cache/ca-render-final/report-sandpaper-client-v2.json`, run
`8681b05dec4499b7a690df8efa38dd8e/run-000001a242e95fb1-e4234be0c91d419c80baf9ed8a4cd082`;
compact evidence `cache/ca-render-final/evidence/sandpaper-client-v2/`.
The newer shared goggles service was not part of these artifacts.

Stationary accumulator goggles (shared service #1932, closing #563):
the exact 1.7.2 `addToGoggleTooltip` and `Util.format` implementations
were inspected in the release JAR. The Additions provider reads the
canonical live controller and emits the released labels, colors, indentation,
and K/M/G energy formatting. Scoped tests passed 105/105, strict Clippy
and a fresh Additions dev-library build passed. The real-client scenario
`tests/client/createaddition-accumulator-goggles.txt` passed 63/63 steps,
including controller/member agreement, 1,250 FE live update, unequipped
absence, reconnect, split, and exact 2,000,000 FE/capacity in each of three
survivors. All three screenshots inspected: 7.5M/8.0M, 1.3K/8.0M and
2.0M/2.0M with correct cyan values and goggles icon. Dark block carriers
remain #1472; configured capacity and moving-contraption readouts are open.
Create SHA256 `F9D9B5688448287186EE5B44B1D4E2EA45546C8F6EC6A80B534492E5317408E6`,
fresh Additions `5F57A9284ABCD5B7BE590725716EEC9B9D119D581DE5C3BB56E48EA4EAAD489B`,
server `9FD4E46A07C37DCCF5351FD39D2327E2A09801D009CD98289C725E6F623AF21D`,
harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`.
Report `cache/ca-render-final/report-accumulator-goggles-v3.json`, run
`49d9841176201b2377c04132c2652417/run-000001a243139a4a-81b0b0696b004f1f9aac6f2e9cd4688e`;
compact evidence `cache/ca-render-final/evidence/accumulator-goggles-v3/`.
The first headless split run returned two inconsistent early reads; the
same saved world reopened with the correct 2,000,000 FE at all three
positions, and the pre-provider control passed. This does not establish
the cause of the initial failure. The stronger client regression checks
all survivors, not just the displayed member.
The strengthened headless scenario explicitly awaits loaded chunks after
restart and polls the exact energy value at each coordinate. Its fresh v2
run passed all checks (`run/ca-accumulator-goggles-settled-v2/scenario.log`).
The diagnostic v1 polling run matched the values at all three positions in
the raw log but failed its regex because it omitted coordinate commas;
the committed checks correct that test error.

Liquid burner goggles: read-only tank/clock provider implements the exact
1.7.2 liquid burner tooltip and Create 6.0.10 contained-fluid rows. Duration
uses the release's strict 20/1200 tick boundaries; creative clocks are read
only from the matching live incarnation. Scoped 107/107 tests, strict
Clippy and fresh Additions build passed. The actual-client scenario
`tests/client/createaddition-burner-goggles.txt` passed 43/43 steps (v2):
empty capacity, controlled NBT water/ordinary fuel fixtures, 750/1000 and
500/1000 mB readouts, 4m and 49s clock changes, restored readout after
restart, omitted clock at expiry, unequipped absence and no render errors.
All three screenshots inspected: filled, restart (500 mB and 4m), empty.
V1 passed 41/41 but its immediate restart screenshot missed the HUD;
v2 adds a live capture window without weakening assertions. The water
fixture isolates display logic; it is not evidence of water burning.
Create SHA256 `F9D9B5688448287186EE5B44B1D4E2EA45546C8F6EC6A80B534492E5317408E6`,
Additions `32DB4E1E2911AED95A434FF1F7481304483AF123848F567D113395670F53AE2D`,
server `9FD4E46A07C37DCCF5351FD39D2327E2A09801D009CD98289C725E6F623AF21D`,
harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`.
Report `cache/ca-render-final/report-burner-goggles-v2.json`, run
`6ea854c8f6b34a5cc3cb82a3ca3f1eb1/run-000001a2433ca5d8-2542bcd0449e4251b54fdc6f511e9771`;
compact evidence `cache/ca-render-final/evidence/burner-goggles-v2/`.
Rebased on `5bf84d831` with unchanged Create, Additions and SDK sources.
This run precedes the merged #1947 server/companion lighting fix and
still shows dark cages/floor holes. Integrated rendering, configured
capacity and live creative refueling readouts remain to be accepted.

Post-#1947 cake-spout lighting regression: the unchanged committed
`tests/client/createaddition-cake-spout.txt` passes 111/111 with both
survival inserts, refusal at 499 mB, exact 500 mB consumption from 501 mB,
two restarts and both cakes recovered. Four screenshots inspected: the
first shows normally lit copper spout bodies and continuous floor; the
last shows the recovered cakes and continuous floor under the depot.
The active screenshot is misframed after reconnect and the completion
frame is too close; nozzle/fluid/animation remains #1960, not accepted.
Server engine tree `2914a49d452cf9fe54f6c7af096b99dbea0570b3` matches
the merged #1947 source at `5bf84d831`; server SHA256
`D0067E8C261982602DFF0D34A4ECE4A3F7E7E5BBF5DCE2AA95C28B9E4CFC5F12`,
Create `F9D9B5688448287186EE5B44B1D4E2EA45546C8F6EC6A80B534492E5317408E6`,
Additions `32DB4E1E2911AED95A434FF1F7481304483AF123848F567D113395670F53AE2D`,
companion `573A35ADBF0A5F6D62CBD04D9D1B7379752D26F46B9271005BAB7F5F31817432`,
harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`.
Report `cache/ca-render-final/report-cake-spout-lighting-v1.json`;
run `c7fbc2c98afa7e4e58613c08a118de4e/run-000001a243557e69-656423bd10174c79bb04a06a09b17d02`,
compact evidence `cache/ca-render-final/evidence/cake-spout-lighting-v1/`.

Combined camera and lighting rerun (v4): merged scenario #1961 passes
114/114 using the same retained artifacts and the corrected camera. All
four frames inspected: both copper bodies and continuous floor visible in
insufficient, active and completed frames, both outputs recovered. The
nozzle and visible fluid/filling motion are absent (#1960). Report
`cache/ca-render-final/report-cake-spout-lighting-v4.json`, compact evidence
`cache/ca-render-final/evidence/cake-spout-lighting-v4/`. Full run removed
after evidence was recorded. #1961 merged at `1665ad5b0`.

Electrical machine goggles: the release's inherited generator/stress rows
and machine energy usage/generated rows are read from the live machine
and Create kinetic network without holding the machine cache lock across
the cross-mod lookup. The motor uses configured RPM even when redstone
inhibits it; alternator output uses effective RPM and stress uses theoretical
RPM. The pump uses its release minimum and zero-speed exception. No ABI or
block-state changes. Scoped rustfmt, Clippy with warnings denied, 108/108
unit tests and DLL build passed. `tests/client/createaddition-power-goggles.txt`
passes 59/59: motor 2048/60 and 4096/120 SU and FE/t, inhibited 0/120;
alternator 4096/90 and 8192/180; pump 15, 60 and 0 FE/t. Restart preserves
all three final readouts; unequipped viewers see no tooltip. Four frames
inspected: HUD text is visible, the pump body is textured and floor continuous,
but motor/alternator bodies appear missing with dark partials (#1992).
This does not establish full model parity. Servo, non-default config and
contraption readouts remain open.
Build base `882d7853f`, retained compatible server engine tree `2914a49d452c`,
server SHA256 `D0067E8C261982602DFF0D34A4ECE4A3F7E7E5BBF5DCE2AA95C28B9E4CFC5F12`,
Create `F9D9B5688448287186EE5B44B1D4E2EA45546C8F6EC6A80B534492E5317408E6`,
fresh Additions `6DAD29A3AF283A16D30D780A469C8D1C3B77F4F906684FBD116EA75C192680A4`,
matching packed DLL `8E6C054064C3A5EA4391CF13D6C612EF2A0EB7964B6DE3BFC11FAA0F46AE22D6`,
companion `573A35ADBF0A5F6D62CBD04D9D1B7379752D26F46B9271005BAB7F5F31817432`,
harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`.
Report `cache/ca-render-final/report-power-goggles-v1.json`, run
`fc017e6e468a69f2738b00c03c245e0e/run-000001a24375d182-7d465746aa0b456a96975de43264c0ca`;
compact evidence `cache/ca-render-final/evidence/power-goggles-v1/`.

Servo goggles extension: the released generator inheritance reports capacity
from active generated speed and the configured consumption even while idle.
The same scenario now passes 69/69 with the additional servo: unpowered
0 SU/60 FE/t, powered 2048 SU/60 FE/t, signed -128 RPM 8192 SU/240 FE/t,
and the final readout after reconnect/restart. All five screenshots inspected;
servo and pump bodies textured, floor continuous, motor and alternator body
defect unchanged (#1992). Changed-package gate selected only createaddition
and passed all 108 tests and strict Clippy. Scoped DLL build and package:
Additions SHA256 `61912BD76EC033050CF60E98C71238E1B9244BD871CD8A77B46470656C5700E4`,
DLL `13F951D69888D5CA95C00436976DCFF945F792044B13825CB71560B3824FDFBF`;
other retained artifacts as above. Base `bf6295e7d`, no new states.
Report `cache/ca-render-final/report-servo-goggles-v1.json`, compact evidence
`cache/ca-render-final/evidence/servo-goggles-v1/`; run
`fc017e6e468a69f2738b00c03c245e0e/run-000001a2438dea0d-ec4de140da1243d4a544ce935ed494ae`
was removed after preserving its evidence. Current-main integration and
non-default configuration still need their own runs.

Tesla recipe goggles: the 1.7.2 observation clock uses the integer average
of the last twenty recipe debits, including zero samples. Store the bounded
history alongside the proposed debit and validate process epoch, block
incarnation and recipe generation before displaying. No added states or
ABI changes. Changed-package gate selects createaddition, 108/108 tests
and strict Clippy passed. `tests/client/createaddition-tesla-goggles.txt`
passes 52/52: actual survival book insertion, absent idle tooltip, stalled
infinity, active 2m, exhausted infinity, exactly 36,000 FE consumed, reset
progress on restart and no tooltip when unequipped. All three screenshots
inspected: textured coil, cyan clock and powered spark geometry. Exact
selection shape and full animation parity remain open. Base `1665ad5b0`;
fresh Additions SHA256 `CDBF5213CB9A688A5FC5D11DBFA1A0B50928A29801E3FEA5B285F2903E1183AA`,
DLL `D4BB73B27D0EE6F647C235062815FE0AF0BE4C8C89FB4A3E75D2CD12655EA0FB`,
other retained server/Create/companion/harness artifacts as above. Report
`cache/ca-render-final/report-tesla-goggles-v1.json`, compact evidence
`cache/ca-render-final/evidence/tesla-goggles-v1/`. Full run removed after
archiving. Current integrated main refresh remains outstanding.

Stationary connector goggles: the 1.7.2 connector, large connector and
small light connector expose the release's mode and actual shared network
pushed FE for the current tick, using read-only graph inspection. The
provider refuses a stale endpoint/topology rather than rebuilding it.
Changed-package gate passed all 108 tests and strict Clippy. Actual-client
`tests/client/createaddition-connector-goggles.txt` v8 passed 71/71: all
three unlinked providers, survival copper spool linking, zero usage before
charging, powered light and pull connector each reporting 1 FE/t, passive
and push modes, restart, source removal returning to zero and unequipped
absence. Earlier v1-v4 failed HUD assertions; v5-v7 could not acquire the
graphical slot. V8 adds separate unlinked/linked observations and waits for
the actual powered block state before asserting the active readout; the
run does not isolate the earlier failure's cause from the server change.
All four frames inspected: correct live rows and textured connectors on a
continuous floor, but cube outlines and detached wire tips remain (#1370).
Relay bank selection requires the shared hit-position extension #1996.
No new block states or ABI changes. Source `8b5e44e9a` with the strengthened
scenario, retained server tree `90a39ee29555` SHA256
`F97813ED9E16274A25E7B93B92B3FB3A76B4495ADB8954BB80322D6D44324653`,
Create `F9D9B5688448287186EE5B44B1D4E2EA45546C8F6EC6A80B534492E5317408E6`,
Additions `90D8D5104230FD066B0006AC32BC00F080B71E70EC0A0E12B6088C2855A5C945`,
matching packed DLL `F4EA21B91904F4CCD9BEE1FAEB41132A431260C648CF6F149C7EBA3470CE5CA7`,
harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`.
Report `cache/ca-render-final/report-connector-goggles-v8.json`, run
`6be51fde547c2106f2dab7515bf1b5f3/run-000001a243c56500-269d6e46d00944729ceca1bb694094a2`;
compact evidence `cache/ca-render-final/evidence/connector-goggles-v8/`.
This is compatible retained-artifact acceptance, not the final integrated
current-main release run.

Rolling mill input particles: consume the full saved input stack with the
merged #1263 effects extension. A processing tick emits the release's
radius-0.5 ring and signed 25-degree tangent displacement with bounded
1/128-block jitter, only after the guarded entity write succeeds. No
emissions while idle, stopped, output-full or empty; nearby viewers only.
Scoped fmt, strict Clippy and 110/110 tests passed. Actual-client
`tests/client/createaddition-rolling-particles.txt` v1 passed 51/51 on
base `a2412dda7`: genuine hopper input, native electrum stack count seven
and name `Mill input` with its actual sprite, vanilla copper count three
and name `Copper input`, opposite signed drives, native observation after
restart, and exact output counts 14/6. All two screenshots inspected:
yellow fragments visible, but black shafts/missing static mill body remain.
Server engine `a7689bc090d8` SHA256
`991939AF4E0727446D65581B5B51B46ABBB4AC5FCF26B9DB3A8536BAEE2D7ADA`,
retained Create `F9D9B5688448287186EE5B44B1D4E2EA45546C8F6EC6A80B534492E5317408E6`,
fresh Additions `0878855098C0AC7A74CCD79CE9ACECCD1ABEB1EA573DB94102156560934FA00C`,
matching packed DLL `CA11FA5D800ECA1227A0982FEA0B8480EF1C6AD4D3B50A372179E7C031DA1E36`.
Report `cache/ca-render-final/report-rolling-particles-v1.json`, compact
evidence `cache/ca-render-final/evidence/rolling-particles-v1/`. Full run
removed after evidence retention. No claim of full current-main acceptance.

Relay goggles: select the focused network from the validated world-space hit
location supplied by the additive block tooltip context (#1996/#2028). Match
the release's orientation-dependent first-available socket order, including
the input fallback when every socket of the focused output bank is occupied.
The provider checks the live endpoint and graph before reading pushed FE;
it does not mutate network topology. No new block states. Additions unit
suite passed 111/111, including both sides of the exact midpoint in every
orientation and the exhausted output-bank case. Actual-client
`tests/client/createaddition-relay-goggles.txt` v1 passed 73/73: both floor
and wall banks, real survival wire links, live 1 FE/t versus 0 FE/t on the
separate networks, restart, source removal and unequipped absence. All three
frames inspected: the correct localized rows and normally textured relay
are visible; oversized selection boxes and floating wire tips remain.
Source `a86caad5f` on the tooltip-hit dependency `b5a7b13b8`; retained
server SHA256 `4FBA2053C7D7B48E41E124110F4ECC912F4A4EA54609C68750EE5E67381E1945`,
Create `0E284D90CCFA7545699EBB1E0FE300D7811F8B224B0BED585D16C4CAD455FC3D`,
Additions `9F6535C45666CBF0CA46A7E23161721C587436AB8C02AAE5418C769F2857D1AA`,
matching embedded DLL `0B3A2E543AE798698F7F77162DBF77AFE7FC08689A0200394A53FEC5719D1A21`.
Report `cache/ca-render-final/report-relay-goggles-v1.json`, compact evidence
`cache/ca-render-final/evidence/relay-goggles-v1/`.

Integrated refresh for #2044: full changed-package root gate and pack build
passed at `47942296e` (base `629708595`, engine gitlink `c4f6caecc510`).
Fresh Create and Additions DLLs were packaged with unchanged released assets
and verified against the embedded DLL hashes. Actual-client v2 passed 73/73,
including restart and zero render diagnostics. All three screenshots inspected:
floor and wall relays are textured, and the focused-bank HUD correctly shows
Push 1 FE/t and Pull 0 FE/t. Exact outlines and wire attachment still require
their shared fixes; this is relay tooltip acceptance, not whole-mod parity.
Server SHA256 `BC49111FEA7B9C43706E3A7A2721E3677C105B00FB395D8F7389F952B4204DDF`,
harness `7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1`,
Create `15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A`,
Additions `524A36B229695FF46CCF8E10737F68005EDE722002B0F68BC56F397A575C8536`,
Create DLL `C764DD7ABD4D31FECC7F2A7FF3332D166ABDF5BD6EB47A7CFB343318E867DBC4`,
Additions DLL `468C2421A4F1944ADB7F3173CC25767A4A149BE01E070D8706A0D4B1A17255C9`.
Report and captures: `cache/ca-render-final/evidence/relay-goggles-v2/`;
run `c412d44c9f1af91dddaf5cfc368cd950/run-000001a244d06961-86a1630632be495ba2b7be386d1fa2c5`.
The subsequent rebase onto `a3562851b` changes Saints Dragons only, leaving
all exercised server, mod, asset and scenario inputs unchanged.

Capacitor gauge (#1949): generic item gauge registration publishes the actual
server-configured capacity and the released cyan 13-pixel bar / compact energy
tooltip. No additional item components, states or Create-specific companion
code. SDK 135/135, Additions 110/110, focused host pack generation and companion
tests passed. Integrated pack build at `eb0e25fa4` (base `e524c6401`, engine
`db8e4c0391ee`) and matching DLLs succeeded. Actual 26.3 client scenario
`tests/client/createaddition-capacitor-gauge.txt` passed 104/104: empty/partial/full,
native depot charge and recovery, reconnect, actual item-energy provider
extraction in three guarded 500 FE commits, preserved name/lore/marker, and
unchanged vanilla/armor bars. All three inventory screenshots inspected: empty
bar hidden, partial/full cyan bars visible and correctly cleared on discharge.
Tooltip rows were checked by the client harness, not visible in the screenshots.
Server SHA256 `4E1F11C6703564CFF6F4A1AFA9C8AC9079B848AB546D24AB4CB8D0B97963F055`;
Create `23E580BC1155621C5C6F62EA42D1AB6529D994E56FC86DCD2CC8DB94640050D9`;
Additions `DCDEC99730CBAD0F526093D3B355345A433ECF1B17AF2C59E98388A2DAE48596`;
fixture `FA175079B928216E688755B3A9D55ADBC5FE8F151F8A2E1ACCBB842CF57CA86A`;
companion `22FAE9887E20910040FC7D2B3D8DFC6F32266BC97577136EADCE799DE50961EF`.
Packed Create DLL `0143799C89E8CF50070A1A6F4E3D1F2FAC61C563DB62D46E2685C06941375357`,
Additions DLL `58B7DCDC006DF33ECA7E3952ABA6E9E147CB84954405AFF3300EF0BEFECF2816`.
Report `cache/ca-render-final/report-capacitor-gauge-v1.json`, evidence
`cache/ca-render-final/evidence/capacitor-gauge-v1/`. Non-default capacity
verified in host and Java tests; integrated configured client staging needs
#1991. Integrated refresh v4 at `c55ac67056b06e8144f126d54329083621cdebe9`
(base `7c5124586`, engine `a6e5734d1b04`) rebuilt the pack and matching DLLs;
required Root/engine/Check succeeded. Actual client passed 104/104 again, and
all three inventory frames were inspected: the empty, partial and full bars,
discharge and restore, and unrelated bars remained correct.
Server SHA256 `F17479E9FB984AEB3493B30D9B71B06F5D04D85FB895709DF1A70500A13D8243`;
Create `A03454624F8238B176B9967A11B24063E79F6CCBA75E3C7DB5ECD0CA9DD6EF0A`;
Additions `28A66710888555148FAB119F551EABE67C97E8921EFF323FAA9178CA48D6EA01`;
fixture `C1DDDD24EE55B5E42C2F9FBAF8556D0E06736E3D73CADC6B9245A2B75892ED85`;
companion `22FAE9887E20910040FC7D2B3D8DFC6F32266BC97577136EADCE799DE50961EF`.
Report and captures: `cache/ca-render-final/evidence/capacitor-gauge-v4/`.
The subsequent rebase retains the ranged ABI prefix and includes unrelated
Create Packager/board and Saints Dragons changes; fresh CI is required on
the rebased branch. The configured client fixture remains open.

Native bioethanol candidate (owner-approved issue state budget 410): the release
CAFluids registration uses 2500 viscosity, 1600 density, 15-tick updates,
two levels per step, slope distance six, resistance 100, white tint and no
source conversion. Both fluids now have their own native source/flow levels
and retain their existing bucket identities. This adds 16 states, bringing
the port to 410 under the owner's approved issue-specific budget. The client
carrier capacity and ABI are unchanged. No engine changes.

Source base `1c6b03bb1`, content.rs blob
`0432729b169c0e08dd21d1b34bb4a210cc07d869`; scoped changed-package gate
passed rustfmt, strict Clippy and 102/102 Additions tests. Fresh dev DLL
SHA256 `34A3D7F7192C7CEF4A0289F2990DB04081699945BF964AC83A94E73E4E6130B5`
matches the DLL embedded in the candidate package. Resource files were
unchanged from the previously validated release package and include both
bioethanol textures. Candidate Additions SHA256
`753CE7EA80EEA1D4A8B26DEEEDAB5ED59D09E44E62F6513CB54BE0131167EC75`,
retained compatible Create `92953EC82E14EA922D62D944D864189C8A68AC15992901847DFB6CD542E5674B`,
retained server `1E9CFC4A30CD629BA346B56160C322B89FC14274745A76854A6966FB92A71EA3`.

Native `ws4-createaddition-bioethanol-world.txt` passed all assertions:
dispenser exchange, levels 0/2/4/6, distinct seed oil control through restart
and drainage, no infinite source conversion. Actual-client
`createaddition-bioethanol-world.txt` v1 passed 50/50 steps, including
survival placement/recovery, exact levels, source/flow model IDs, both
resolved textures, white tint and restart. All three screenshots inspected:
yellow translucent stepped levels before/after restart and dry floor with
the recovered golden bucket. Continuous sloped surface parity remains
#1907; restart changed daylight, so the frames are not a pixel comparison.
Report `cache/ca-render-final/report-bioethanol-world-v1.json`, run
`789aef8315bc114e3d951e538c165715/run-000001a242b3a409-fcd175240f1c4d00986e9af9b4200b8d`;
compact evidence `cache/ca-render-final/evidence/bioethanol-world-v1/`.
This is candidate gameplay evidence, not full-pack coexistence or release
acceptance.

Candidate refresh at `84cb342be` on `dfa2d0692`: gated SDK 148/148,
Additions 111/111 and strict Clippy passed. A fresh matching DLL
`A8CECFE5B5EEAE74314273B3526791B021F6497A800896FC5256BF6279183E94`
was embedded into Additions package
`B6376D8DF0DCD3E19ABD5E147488AEF442B070C54E4DA930BC2B45B232BF496E`,
with both released fluid textures and retained Create
`A03454624F8238B176B9967A11B24063E79F6CCBA75E3C7DB5ECD0CA9DD6EF0A`.
The first native refresh used server
`F17479E9FB984AEB3493B30D9B71B06F5D04D85FB895709DF1A70500A13D8243`
and failed registration: `missing required interface moddedmc:items version 1`.
Only Create loaded; the eight fluid assertion failures do not exercise the
candidate. The item gauge now follows the existing ranged profile ABI field;
the older retained server is incompatible with that current table layout.
Failed run `run/additions-bioethanol-dfa2d069-v1/scenario.log`; use a matching
current integrated server for the discriminating rerun. Cap remains 410/400.

Matching integrated server build (Pumpkin `5390dc5ea8eb3505b17bc058378adce707d8748c`)
passed on the same source; pack-dev SHA-256
`FC2893A18C4B8FEE23FB75DB9A4E662AF7AB333773C7838ADF8A333680C71CD0`,
bot SHA-256 `2D21D8F908D2123E9BCFFB0C5CDDCA8736886299E0DA126793CB8C18D22A2A57`.
Native v2 passed all assertions, including dispenser placement, exact levels
0/2/4/6, restart, bucket recovery, complete drainage, separate seed oil and
non-renewable source behavior. Real-client v2 passed 50/50 on those exact
server and package artifacts, using harness SHA-256
`7E6331B92873FD54ED843FAC80322C4E5422A0552411230378070A2AF85924F1`.
All three captures inspected: translucent yellow stepped fluid, same geometry
after restart under darker daylight, and empty floor with recovered bucket.
Report and captures `cache/ca-render-final/evidence/bioethanol-dfa2d069-v2/`.
Native v3 repeated the pass with retained log
`run/additions-bioethanol-dfa2d069-v3/scenario.log`.
This resolves the stale ABI test-artifact failure, not the 410/400 cap or
shared native-fluid slope rendering limitation (#1907).
Servo wrench orientation has a tracked 297-step client scenario covering six axial placements, four rolls per face, off-axis wrench rotations, and restart persistence. The 26.3 client run passed 297/297 assertions with no render errors. I inspected all six terrain-ready captures in `cache/ca-render-final/evidence/servo-wrench-v1/`. The run used cached pack and mod artifacts built on Dec 5; their SHA-256 values are recorded in the report. The test source was promoted unchanged from `cache/ca-render-final/createaddition-servo-wrench-client-v1.txt` to `tests/client/createaddition-servo-wrench.txt`.
Fresh native food/fuel regressions on 2026-12-06 used Create SHA-256
`15FEFA154084768384DB9D422D2F2783EBE56072C05C7B09256706E72BBF095A`,
Additions `A236D26A3C13A061F6393691C5165C008BB233D811B4A9B9EE7841D08680D593`,
and server pack `FC2893A18C4B8FEE23FB75DB9A4E662AF7AB333773C7838ADF8A333680C71CD0`
(all built Dec 5). `ws4-createaddition-cakes.txt` passed fresh/restart:
chocolate and honey bite states, hungry-only eating, 3 food/1.8 saturation,
cake-slice statistics, comparator outputs, candle conversion, support removal,
and the configured biomass block fuel value survived restart.
`ws4-createaddition-biomass-fuel.txt` passed fresh/restart: the pellet gave a
furnace 6400 burn ticks and a smoker 3200; each produced three expected outputs
and consumed its pellet, all persisting across restart. Logs:
`run/w1-cakes-refresh-20261206/scenario.log` and
`run/w1-biomass-fuel-refresh-20261206/scenario.log` (ports 25840 and 25842).
These runs validate the retained Dec 5 package set, not newly built binaries.
The 57,600-tick fuel still serializes to `lit_total_time=-7936s` and the client
flame indicator is tracked separately by #1779; no duration reduction or UI fix
is included here.

The fresh/restart barbed-wire movement scenario also passed on the same retained
Dec 5 package set. A falling item remained near the wire while a control item
fell clear; a pig that struck the wire lost two health points. The persisted
wire and both movement probes passed again after restart. Log:
`run/w1-barbed-movement-refresh-20261206/scenario.log` (port 25844).

Release loot verification: `ws4-createaddition-release-loot.txt` now expects
`Unknown item 'createaddition:liquid_blaze_burner'` when checking the burner’s
itemless registration. The block correctly drops one Create blaze burner and
one Additions straw; cakes still produce zero items. The corrected complete
loot scenario passed through save/restart and all post-restart item checks on
the retained Dec 5 artifacts above. Log
`run/w1-release-loot-refresh-20261206-fixed/scenario.log` (port 25848),
SHA-256 `2BB976EC78C3AFE85C81DFDCC1C099CE658AB16AC3BD2A78FCB56750F8D1E570`.
The prior failed run used the same pack and exposed only the mistaken expected
command response; it is retained at
`run/w1-release-loot-refresh-20261206/scenario.log`.

Release model parity: real-client resource reloads exposed missing biomass pellet
block assets. Restored `models/block/biomass_pellet_block/{block,item}.json`,
`models/item/biomass_pellet_block.json`, and the exact top/side/bottom textures
from the pinned Create Crafts & Additions 1.7.2 release jar. The models parse as
JSON and the Additions crate compiled and packaged successfully; artifact
`target/mods/createaddition.mmc`, SHA-256 `5A10A601DF55F43C168A95A84D591FC803FA1229679B0CCDAADDCDCF1240A15C`.
The first mechanical crafting client run reached and passed the first restart,
then timed out on the next camera command after reconnect (line 510, 30000 ms
default); that command now allows 60000 ms. The follow-up full client
run was blocked before start because the machine-wide graphical slot was occupied.
Await a free client slot, then rerun `tests/client/createaddition-mechanical-crafting.txt`
against the rebuilt Additions package and inspect its screenshots and render-error
assertion before marking client acceptance.
Current-base follow-up: the mechanical-crafting branch is rebased on
`origin/main` `53c2119a8` and pushed as PR #2084 head `65cf1096d`.
`git diff --check origin/main...HEAD` passed and the worktree is clean.
`cargo test -p createaddition` ran through the repository build gate and passed
the crate's 111 tests; Cargo also ran tests for selected workspace dependencies.
The generic `scripts/check.ps1 -Changed` classifier treats `tests/client/` as
unclassified and falls back to all packages, so that broad run was stopped and
not counted as validation. Fresh PR CI has lint and agent-budget checks passed;
other checks remain queued. A full client rerun is still pending because the
machine-wide client slot is occupied by unrelated survival and Waystones/CORPSE
scenarios. The exact rebuilt package and server must be used for the rerun; the
retained package hash above does not represent the rebased current-base branch.

For the mechanical crafting client scenario, supply the original 1.7.2 JAR
through `MODDEDMC_ASSET_JARS` alongside the Create release. The biomass
pellet block uses its original models and textures from that local JAR.
