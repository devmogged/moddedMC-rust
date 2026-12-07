# Easy Villagers integration — Wave 1

## Issue #195 parity and verification

1. **Station timing.** Auto Trader and Breeder use completed tick boundaries.
   Incubator exports on the first active tick at adult age 21 with room in
   output, and Converter admits eligible ingredients on its first active tick
   and finalizes from the saved timer. Iron Farm preserves the remainder of a
   sampled interval after production. The earlier tick-boundary and Auto
   Trader reopen scenarios passed on `dc84203df` (PR #2147 preview). Those
   results predate this branch and its merged host.
2. **Item and villager custody.** Portable stations, live and unloaded UUID
   safeguards, player capture and release, dispenser release, native hopper
   pushes, dropper feeds, hopper minecart output and managed Viewer checkpoints
   are implemented. The capture, release, dropper and minecart fixtures
   terminate on both sides of the journal decision and twice during recovery
   before retirement. Integrated replay and survival results are pending.
3. **Trader interaction.** Both traders resolve workstation professions using
   the native POI registry. A book opens the station merchant, which settles
   the selected quote directly from the player's inventory and commits the
   resident's offer, XP and gossip. It awards the trade statistic and player
   XP after a successful settlement. The rebindable C action and optional
   original cycle button use the same server-authoritative reroll action.
   Live merchant settlement, reroll and restart still need an integrated run.
4. **Machine and Viewer screens.** A book opens the managed Auto Trader,
   Breeder, Incubator, Converter, Farmer and Iron Farm inventories. Occupied
   Viewers open their resident inventory and armor. The optional original-art
   pack uses the released layouts and textures, including the Auto Trader
   quote, both arrows and out-of-stock overlay, and the Viewer's head-to-feet
   equipment row. The companion layout tests verify native slot bindings.
   `tests/client/easy-villagers-stations.txt` checks graphical screen selection,
   arrow input and the Viewer inventory. Its graphical run is pending.
5. **Controls and presentation.** The rebindable V action uses the same
   journal as sneak capture. Capsules and station residents show native
   age, type and profession. Traders show their workstation, the Farmer
   shows its crop stage and Breeder parents face each other across a bed.
   Converter shows an infection partner and the resident shakes while curing.
   Iron Farm shows a zombie and a periodically flashing golem in the final
   ten seconds. Companion packet tests cover phase flags and clearing. Live
   appearance and sound checks are pending.
6. **Integrated acceptance.** Run the survival, datapack, multiplayer,
   restart and forced-crash fixtures with a pack and server built from the
   merged branch. Run both Easy Villagers client fixtures against that build.
   Check capture and hopper item conservation, the sound volume catalog in
   the served resource pack, and the host regression
   `namespace_assets_include_sound_volume_catalog_without_custom_sounds`.

### Round 3 continuation (2026-12-07)

Merged main at `77465b068` and aligned the existing Pumpkin checkout to the
merged gitlink `52929e123`. The ABI index and Git whitespace checks passed.
The integrated build was requested through the machine-wide build-slot
wrapper with Cargo limited to one job. Both feature slots remained occupied
beyond the handoff's acquisition limit, so the queued request was stopped
before Cargo started. No new server, mod package, or runtime acceptance
result is claimed for this tree. The older diagnostic binary is not a
substitute for the merged server.

Both client fixtures now assert the villager celebration sound immediately
after resident installation. The merchant fixture also opens an untraded
novice's deliberately non-native offer, clicks the original-art cycle
button, retrieves and releases the villager, and checks that native offers
replaced the old offer while the player's inventory was unchanged. These
are authored assertions awaiting a graphical run, not accepted results.
The six verification items above remain open, including the sound-volume
catalog host regression, exact-package survival and crash runs, graphical
inspection, and the rebindable merchant key and sound-volume behavior.

### Round 5 continuation (2026-12-07)

The merged `c0799572c` tree (Pumpkin `1cb57e79f`) built the
original-screen-art package through the shared build-slot wrapper.
The package SHA-256 is
`3a29bfb41badb964e8b78a157a69687c75cc13b006f5b8fcdaa6b1df72166466`.
It contains the ABI 1 manifest, Windows library, seven recipes, the
sound-volume catalog and six GUI textures. Each of the six textures
matches the pinned 1.1.49+26.3 release JAR byte for byte.

The merchant scenario now also rebinds the cycle action to J. It checks
that C leaves a fresh novice's deliberately non-native offer unchanged,
then presses J through the active merchant screen and checks the released
resident's original UUID, regenerated offers and unchanged player
inventory. The 26.3 client testkit's `compileJava` passed with this
change. The integrated server and client runs are still pending:
the concurrent host validation occupied this worktree's Cargo target,
and the runtime binaries were not available.

### Built packages and local checks

Source `165ee6436`, Pumpkin `1ecc24f85`, Easy Villagers release
`1.1.49+26.3`. Clippy with all targets, all features and warnings denied,
96 mod tests, 137 companion tests, formatting and the ABI index check
passed. Both packages contain seven recipes and the source sound volume
catalog. The optional package contains six textures that match the release
JAR byte for byte and the port's screen catalog.

| Windows package | SHA-256 |
| --- | --- |
| Default | `1064af2ea589cb73ab1519d2fb9457b66904225d472c39f4dcea9bddc5b21a44` |
| Original screen art | `a07a0047e07665b65c9bcc018470e360ba417d718e2ef21f91a361b082ecea5f` |

### Original screen pack

Use the Easy Villagers **1.1.49+26.3 NeoForge release JAR** with
`scripts/pack-easy-villagers.ps1 -Jar <release.jar>`. The script stages the six
GUI textures from the supplied JAR and the port's screen catalog. The default
`scripts/pack-mod.ps1 -Crate easy-villagers` keeps the vanilla inventory screens.
The optional local build uses the project's Fabric 26.3 companion. The
`easy_villagers\:cycle_trades_button_location` entry in the companion's
`moddedmc-player-actions.properties` accepts `top_left`, `top_right` and `none`.

### Real-client sound checks

With Blocks volume enabled, listen for occupied stations, compare an empty
station, and check the converter's infection, cure and conversion, the iron
cycle's final ten seconds, successful breeding with five heart particles,
farmer harvest and trader restock. Check placement and removal cues, matching
and mismatched jobsites, seed planting, failed deposits and full-inventory
withdrawals. Restart between phases and verify finished cues do not replay.

Set the companion's local `easy_villagers\:villager_volume` to 0, 0.25 and 1
and reload resources each time. Ordinary villagers and unrelated sounds should
retain their volume. With two connected players, give one player capsules
including one in their offhand. Check that the owner alone hears occasional
capsule sounds and that `villager_inventory_sounds: false` disables them on
restart.

## Source changes and evidence

- Stock-client trader selection and failed manual trades now show the actual
  selected offer's ingredients, result and remaining uses. The source preview
  (`AutoTraderTileentity.java:159–187`) and trade execution use the same
  pricing rules; the Rust action bar shares that calculation with its
  transaction, including native stack limits. A focused regression covers a
  two-ingredient trade and the exhausted offer without changing the menu.
- Component-constrained payments follow the source ItemCost predicate
  (`AutoTraderTileentity.java:93–108`): unrelated components do not disqualify
  payment. Native effective-component lookup includes registry defaults;
  the regression rejects a wrong required value without spending it, then
  accepts matching payment with additional data and preserves the remainder.
- Auto Trader inventory merges now treat absent and empty component patches
  alike, matching native stack identity in the source's
  `ListAccessItemStacksResourceHandler`. The full-bank regression admits
  only the single available unit, rejects further input, and accepts the
  remainder after a slot is freed.
- The crop admission predicate is now exercised as one unit with custom
  plantable tags, block mapping, explicit ID and tag blacklist entries
  (`FarmerTileentity.java:84–95`). Rejected seeds leave the entire saved
  station unchanged. The datapack scenario additionally marks beetroot both
  plantable and blacklisted while allowing nether wart, then checks the
  mature crop and simulated golem loot as before.
- Sneak-removal now prefers the selected empty main-hand slot across station
  families, following the source's resident/seed/workstation removal branches.
  The trader survival scenario retrieves the preserved resident directly
  into hotbar slot five and releases it from there, checking UUID, XP,
  level, gossip and the custom offer data.
- Breeder and converter ingredients now resolve the native effective
  `villager_food` and `potion_contents` components, following
  `BreederTileentity.java:189–229` and `ConverterTileentity.java:147–152`.
  Default components and explicit removal are respected; the food regression
  verifies both accepted native serialization forms and exactly one
  24-nutrition debit after reload.

- All **eight** pinned block registrations now cover Auto Trader, Trader,
  Breeder, Incubator, Converter, Farmer, Iron Farm and Inventory Viewer.
  Seven shaped recipes follow the pinned source's ingredients; Inventory Viewer
  is present only as a creative/command-obtainable block upstream.
  Common `c:glass_panes/colorless`, `c:ingots/iron`, `c:dusts/redstone`
  and `c:ingots/netherite` tag fallbacks are bundled to resolve recipes on
  stock clients even when no other mod populates these tags.
- `lib.rs` multiplexes one of each ABI callback (block use, ticking,
  replacement and item-input offers) across all station kinds, avoiding the
  callback registration collision that separate modules would create.
- `utility.rs` persists all station inventory, captured villager snapshots,
  owner, crop, selected offer and timers inside the block entity; reads are
  validated and transfers require compare-and-replace of exact incarnation
  plus previous bytes. Hopper simulation performs no writes.
- `trading.rs` now supports both source Auto Trader pricing (caps demand at
  base) and manual Trader pricing (full displayed demand) with the same
  transactional trade engine. Both recalculate source universal reputation
  from all positive weighted gossip types; manual trades add two vanilla
  `trading` gossip points for the acting player's UUID. Existing offers advance
  vanilla demand before uses reset on restock, and successful trades advance
  career level at vanilla XP thresholds. The saved-merchant host interface
  initializes missing offers and appends native offers on career advancement
  before the trade and resident snapshot commit together.
  A novice Trader can adopt a workstation's mapped profession before or
  after installation, while experienced villagers preserve career data.
  Restock deadlines use pinned defaults of 1,200–3,600 ticks and persist
  across restart. Breeder newborns use the station's biome type through the
  optional worldgen lookup when available; unavailable lookup falls back to
  the parent type.
- `lib.rs` now checks both sides of the live riding graph before capture:
  `Entity::vehicle()` rejects a villager that is itself mounted and
  `Mobs::passengers()` rejects a villager carrying any direct passengers.
  This is mandatory because the shared MobStorage serializer strips the
  `Passengers` field. Release also checks the UUID against loaded entities
  before calling the host's own duplicate-aware restore. UUIDs are converted
  from the saved int-array using big-endian words, matching the mobs API bytes.
- `utility.rs` rejects a second capsule with a UUID already resident or queued
  in either item bank of the same station; newborn UUIDs are checked against
  all resident/queued villager identities before the food/output transaction.
  Persisted stack counts are validated against `minecraft:max_stack_size`,
  and a saved duplicate UUID anywhere in those three storage locations is
  rejected on reload.
- The converter waits at its completed timer until the recorded owner is
  online in any dimension, preserving its consumed ingredients and resident
  snapshot while offline. Auto Traders age baby residents even when idle.
- Farmer and iron-farm cycles now commit partial loot and reset even when
  output is full (cached 1.1.49 FarmerTileentity.java:140–155 and
  IronFarmTileentity.java:77–90). Regression tests cover a full bank,
  partial harvest, and restart before capacity becomes available.
  Live checklist: fill all four output slots, advance the crop/golem cycle,
  save/restart, free a slot, and verify no old harvest appears before the
  next cycle. The converter, incubator, breeder and trader retain their
  separate transactional output semantics.
- Manual deposits and withdrawals now use the shared player-item transaction
  API to compare both physical inventory slots and the exact block-entity
  incarnation. This removes the previous split commit/refund path. Source
  InventoryViewerBlock.java:60–99 drops a resident capsule when the player's
  inventory is full. The host journals the exact resident removal and capsule
  spawn at the station together. Other station withdrawals require room for
  the entire stack. Creative commodity deposits retain the held item; villager
  capsules are always consumed. The Viewer scenario checks full-inventory
  menu rejection separately from the resident drop and verifies the recovered
  resident after restart.
- The release boundary rejects malformed canonical named equipment before
  spending a capsule, just as it rejects malformed legacy armor. The converter
  regression now covers a finished cure with an online owner and full output
  through another save/reload: ingredients and resident remain intact until
  a slot opens, and cure gossip is applied only to the resulting capsule.
  Source capability registration (ModTileEntities.java:47–53) ignores the
  side, so the automation fixture now feeds the Auto Trader from above and
  from the west before verifying the output below.
- `trading.rs` rejects villager capsules as merchant inputs or results and
  rejects malformed/non-stackable-overflow output items before any trade
  mutates the staged inventory or villager NBT.
- Inventory Viewer opens an editable stock chest UI for eight native inventory
  and four serialized armor slots. Native equipment fitting and binding effects
  govern armor edits; villager pickup predicates govern inventory insertion.
  Managed menu changes compare exact slot preimages and commit using block
  entity incarnation and NBT CAS. Resident removal or external inventory changes
  invalidate old views.
- The recovered implementation was checked against the 1.1.49+26.3 source
  and its stale test call and Clippy warnings fixed. The current host had no
  vanilla-villager interaction or storage support; the Wave 1 branch adds
  that explicit support, including sleeping/mounted capture rejection,
  without changing ABI offsets. Seed-only farmer growth now matches the
  source. Runtime and packaging remain coordinator gates.

## Exclusive gates

1. Run the Wave 1 locked crate checks and the locked host check according
   to the shared brief. Only the coordinator runs packaging and live scenarios.
2. Under the pack gate run
   `scripts/pack-mod.ps1 -Crate easy-villagers`, inspect the package's
   `mod.json`, DLL, item model and seven crafting recipes.
3. Under the runtime gate run each `tests/scenarios/easy-villagers-*.txt` in a
   **fresh separate run directory with a dedicated port**, e.g.:
  `scripts/scenario.ps1 -Scenario tests/scenarios/easy-villagers-utility-trader-survival.txt -RunDir run/easy-villagers-trader -Fresh -Port 25671 -Keep`.
   Include previous `capture-release`, `auto-trader*` and new incubator,
   converter/iron, trader, Inventory Viewer, breeder/farmer, multiplayer-crash
   scenarios. Start with the fastest
   capture/release and single-station cases before long timed mechanics.
4. Inspect the actual logs and live output/UUID conservation. Fix source or
   fixture assumptions on a failed run; do not confuse console tests with a
   graphical Minecraft Java client's actual visual GUI.

## Fixture ordering and readiness

Every remote 1020–1033 scenario now force-loads the complete test region
**before** `fill`, `setblock`, `summon` or teleport. Villager capture
scenarios wait for the spawned villager to become queryable by `data get
entity` before sending an entity-interaction packet. Restart segments
re-establish force-load before any block probes. This prevents false failures
from unloaded regions or entity readiness races. The `utility-multiplayer-crash`
fixture saves both deposits first, forcibly kills its server, then checks the
persisted contents and their one-shot withdrawal after restart.

Fixtures that used a two-second startup delay before their first `fill` now
wait for all four chunks to load. A focused console run confirmed that the
readiness condition completed before the 169-block setup fill.

## Generic host gaps for prime

- **Entity capture journal available.** The fenced entity image supplies the
  capsule NBT. One transfer decision credits the player and removes the
  villager from the world. The empty main hand is preferred, then the first
  empty main inventory slot. A full inventory leaves the villager in place.
  The host rejects sleeping villagers, mounts and passenger trees before
  encoding. The forced-crash scenario covers both sides of the journal decision.
- **Hopper operations:** The existing `moddedmc:item_input` output extension
  now serves the source's output resource handlers. A read-only one-item peek
  is followed by a semantic stack match and block-entity CAS. The manual
  Trader has no resource handler; Farmer and Iron Farm reject inbound items;
  Breeder accepts only food from automation; Inventory Viewer exposes its
  eight inventory slots, excluding armor and villager installation.
  Native hoppers, feeding droppers and hopper minecarts commit their slot
  and the station's matching record through the shared journal.
- **Merchant UI:** The native merchant screen settles the displayed offer
  against the player's inventory and the saved villager. Native offer
  generation and career advancement use the saved-merchant interface.
  The Auto Trader's managed inventory shows its selected automatic price
  and has previous and next controls. Manual trades combine the current
  Hero of the Village discount with the reputation price.
- **Inventory Viewer durability:** The managed menu commits the exact player,
  cursor and block entity together. The viewer lifecycle and crash scenarios
  still need integrated runs.
- **Datapack loot/harvest:** Farmer uses the live villager-plantable-seeds
  tag, native crop age states and block loot; Iron Farm rolls the native
  golem loot table with a synthetic lava-death context. These operations
  are already wired in `utility.rs`; live datapack verification remains.
- **Game UX:** Managed inventory layouts, the native merchant and transient
  block entity presentation support the station interactions. The released
  screen atlases are available through the local packaging script. Rendering
  and sound still require the real-client checks above.

Do not report exact Java-mod parity or runtime verification until the new
source passes targeted Cargo and the corresponding survival scenarios. Avoid
other agents' build/runtime processes and working-tree changes.

## Automation and lifecycle coverage (2026-12-01, static wave)

Cross-checked the seven source capability registrations in
`ModTileEntities.java:47–53` and each tile entity's handler construction in the
cached 1.1.49 release. Faces are ignored by the source. The native host still
registers a rejecting input callback on output-only/manual machines to prevent
the physical barrel stand-in from becoming an unintended vanilla inventory.
An extraction hopper normally pulls from the block above it; side-facing
insertion is tested separately. No claim is made that a vanilla hopper can
pull horizontally.

| Machine | Source automation and progression | Authored scenario / static regression | Runtime check still required |
| --- | --- | --- | --- |
| Auto Trader | Any face, 4 input / 4 output; one trade per 20 ticks; input, uses, XP and full result commit together; matching workstation restocks after 1,200–3,599 ticks. | `utility-automation` (top + west inputs, full receiving hopper, unblock one slot, bottom output, restart); `auto-trader*`; trading full-output rollback tests. | Run all three auto-trader fixtures and automation; fill all four station output slots, verify a fifth trade does not spend inputs or increment uses/XP, drain one slot, verify exactly one retry and restart. |
| Trader | No item capability; manual trade and matching-workstation restock; novice profession assignment; full demand pricing. | `utility-trader-survival` now checks blocked top input and bottom extraction, two manual offers, XP/level/gossip after release. | Verify diamond remains in upper hopper, both output items reach player, restart and restored XP/level/gossip. Real merchant menu, fresh career offers, Hero discount and dynamic POI registry remain host dependencies. |
| Breeder | 4 food-only inputs / 4 capsule outputs; two adult residents installed manually; 24 nutrition per baby, every 1,200 game ticks; transaction aborts when output full. | `utility-breeder-farmer` manual birth plus west hopper food, invalid stone rejection, lower capsule output and restart; expanded full-bank rollback/reload regression. | Verify exact food consumption, unique baby UUID and Age -24000 before aging, no food/parent loss while output full, next scheduled cycle after freeing one slot, and hopper capsule persistence. |
| Incubator | 4 capsule inputs / 4 capsule outputs, +2 age per baby tick and >20 adult threshold; finished adult waits in resident slot when output full. | `utility-incubator`, `utility-automation` now uses a real hopper menu, stone rejection and lower output; full-bank/reload regression. | Verify actual hopper insertion through menu, stone rejection, advance baby to adult, full-output wait and retry after restart, same UUID on release. |
| Converter | 4 typed inputs / 4 capsule outputs, one apple + one weakness-component carrier + one capsule; 6,180 ticks to finalization, online owner and free output required. | `utility-converter-iron`, `utility-automation` now routes the capsule through a real hopper menu and uses long-weakness tipped arrows; regression covers distinct ingredient consumption, offline/full output/restart. | Verify hopper menu slot 32 transfer, pending ownerless cure at 6,180, empty-hand ownership claim, exactly one cure, one arrow retained, original UUID/XP and owner gossip, no repeat after restart. |
| Farmer | 4 output-only slots; seed installed manually; crop grows without resident, harvest needs adult farmer; 1 in 10 chance per 20 ticks; source discards newly generated overflow and resets. | `utility-breeder-farmer`, `utility-automation` checks blocked seed hopper and harvested wheat; full/partial output cycle regressions. | Verify seed remains in feeder, correct farmer profession and crop reset, full bank retains existing contents, next harvest only after new growth. Native datapack crop tags/loot are wired; verify custom crops and blacklist configuration separately. |
| Iron Farm | 4 output-only slots; any resident advances 4,800-tick timer; source commits fitting golem loot and resets even when bank full. | `utility-converter-iron` now covers rejected top input, lower iron output and restart; full/partial bank regressions. | Verify 3–5 ingots per cycle, 0–2 poppies, stone feeder unchanged, existing full bank unchanged and timer reset, no retroactive loot after restart. Native datapack golem loot evaluation is wired; live override verification remains. |
| Inventory Viewer | Eight ordinary inventory slots available on all faces, armor excluded; resident age is frozen; no hopper install of a resident. | `utility-inventory-viewer` exercises full inventory rejection, concurrent editable views, slot preservation, native head equipment, stale resident removal and restart/release; `utility-viewer-lifecycle` covers component-bearing hopper transfers and block replacement. | Verify exact items, UUID, one-item equipment limits and stale-click rejection; run both scenarios on the integrated host. Cross-file crash durability remains separate. |

For every machine with a full destination, verify the receiving hopper cannot
void the source item, then free a slot and verify the same component-bearing
stack is transferred exactly once. Breeder, incubator, converter and trader
transactions retain inputs/residents and all existing outputs until a complete
result fits. Farmer and Iron Farm intentionally match the source's different
rule: only *newly generated* overflow is discarded; no already stored output
is overwritten. The player withdrawal path retains entire stacks if inventory
space is insufficient.

All fixtures in this section are authored and statically reviewed, not executed.
The coordinator must run the exact-commit locked crate test and Clippy,
package the verified binary, and run scenarios on fresh dedicated ports.
The `utility-viewer-lifecycle` fixture covers fixed-slot identity, distinct
custom-data markers on player/hopper transfers, confirmed chunk unload/reload,
occupied replacement, capsule recovery, reinstallation and final UUID,
equipment and inventory component checks. The new unit regression stages a
hopper peek before a player removes its item; the stale peek cannot consume a
different component-bearing item, including after save/reload. The converter
fixture also asserts the original captured UUID and both exact gossip values
against Alice's offline UUID, even after Bob attempts to claim the cure.
The full-output trade regression now frees exactly one of four slots and checks
one successful retry without affecting the other three slots.

### Four-slot station acceptance fixtures

The following independent scenarios fill all four actual station output slots
through normal production, checkpoint with a pending fifth result, restart,
and allow exactly one result to retry. No output NBT is injected. Source:
`AutoTraderTileentity.java:43–90`, `BreederTileentity.java:127–161,180–230`,
`IncubatorTileentity.java:35–80`, and `ConverterTileentity.java:49–108`.

| Scenario suffix | Authoritative conservation checks |
| --- | --- |
| `auto-trader-full-output` | Five emeralds, four 64-bread outputs, one emerald left and four uses/120 XP while blocked. One player withdrawal allows the last trade. Total 320 bread, five uses/125 XP, original resident UUID. |
| `utility-breeder-full-output` | Thirty bread, four babies and six bread left after a blocked cycle; one withdrawal and next scheduled boundary consume the last six bread. All five babies must release as distinct live entities, both original parent UUIDs recover. |
| `utility-incubator-full-output` | Five known captured UUIDs, four output capsules and fifth adult retained with Age greater than 20. After restart a real hopper with four full sentinel slots takes exactly one capsule, allowing the fifth to complete. Lock hopper, transfer recovered capsule through its actual menu, release all five UUIDs with original XP. |
| `utility-converter-full-output` | Five distinct captured UUIDs, four completed outputs and fifth resident at 6,180 ticks, one reserve apple and long-weakness arrow after five starts. Only the cure timer is advanced by command. After retry, release all five UUIDs and check XP and both exact owner-targeted cure gossip values; recover the two reserve ingredients and check potion component. |

The incubator advances adult age while blocked, as in
`IncubatorTileentity.java:63–79` and `VillagerTileentity.java:89–100`.
It now attempts output after every active tick. The converter retains a
saturated progress marker while its output or owner is unavailable.
The integrated scenarios still need runtime validation.

### Farmer and Iron Farm overflow and replacement

The `utility-farmer-full-output` and `utility-iron-farm-full-output`
scenarios initialize four valid 64-item production stacks directly in the
native serialized bank. This controlled setup avoids hundreds of production
cycles; it does not establish that a naturally filled bank works. Residents
and the farmer seed are installed through actual player interaction. Only
the initial bank and cycle counters are injected.

Both fixtures verify the entire bank is unchanged across a blocked harvest
or golem cycle and a confirmed chunk unload/reload. After another blocked
cycle, one player withdrawal leaves an empty slot; a newly advanced cycle
produces exactly one wheat or three to five ingots. A lower hopper with one
item of capacity takes exactly one seed or poppy, and the player takes the
remaining 63. Replacement drops are checked separately: 64 of each stored
commodity, the farmer's one installed seed, and one resident capsule. The
capsule is reinstalled in a new station, recovered and released with its
original UUID and XP; the farmer must retain its assigned profession.
These checks exercise the loose-drop fallback for oversized stations.
The fixtures are statically reviewed and runtime pending.

All five remaining station families now have confirmed chunk-unload/reload
steps in their existing acceptance fixtures, with a separate cold restart.
The four producing stations retain their full bank and pending state
(Auto Trader uses/XP and emerald, Breeder food and parents, Incubator adult
and empty input bank, Converter owner UUID, timer and reserve ingredients).
The manual Trader retains its selected offer and pending iron result across
unload, then recovers its lectern and original resident from an occupied
replacement after restart. Its receiving hopper is locked for loose-drop
recovery; the input hopper retains its original diamond. A new producer
regression stages a hopper peek, removes the output by player extraction,
refills the slot with a different component-bearing item or villager UUID,
reloads the state and rejects the stale transfer. It then checks one-item
hopper transfer and exact remaining drop contents. These remain unexecuted.

Four separate occupied replacement scenarios now cover the Auto Trader,
Breeder, Incubator and Converter. They use real captured residents, normal
input insertion and genuine production; only the converter cure timer is
advanced by command. The Auto Trader retains one emerald after four allowed
trades and verifies 255 bread on the player plus exactly one new bread in a
nearly full hopper, original UUID, four uses and XP 120. The Breeder retains
five marked bread after four births, recovers five capsules via player and
replacement and the sixth through the receiving hopper menu, and releases
both original parent UUIDs and four distinct newborns. The Incubator recovers
four finished outputs, an adult waiting for output space and one queued baby,
checking all six UUIDs, XP and age class. The Converter recovers four cured
outputs, the finished but uncommitted resident, a queued capsule, one marked
apple and one marked long-weakness arrow. All six UUIDs and XP are checked;
only the four completed outputs may carry Alice's cure reputation.

Both the Incubator and Converter then exercise a fresh replacement station,
asserting that the old utility record is absent. A locked upper hopper
receives a captured capsule through its five-slot menu; unlocking it while
the player inserts a second marked capsule gives both paths an opportunity
to commit. Two completed capsules are split between the player and a lower
hopper with exactly one free slot, then released with their exact UUIDs,
XP and distinct diamond inventory markers. The Incubator checks adult age.
The Converter additionally combines one feeder apple with two player apples
carrying the same marker, receives three marked long-weakness arrows, and
recovers exactly one of each after two cures. Bob claims the replacement
converter: its stored owner bytes and both new villagers' gossip must target
Bob (20 major positive, 25 minor positive), never the old owner Alice.
The final input, resident and output banks are empty.

The Auto Trader and Breeder replacement fixtures now also combine player and
top-hopper commodity input during normal production (four plus one emeralds,
and twenty plus nine marked bread). After the existing occupied replacement
and release checks, the empty Auto Trader receives three marked diamonds and
the empty Breeder six marked bread from both paths. Neither can produce
anything without residents; manual withdrawal returns the exact count and
marker and leaves the input bank empty. All eight station families check that
command replacement starts without the old station record before any new
installation. The oversized station exercises the loose-drop fallback.

The manual Trader survival fixture now checks the exact two-trade reputation
of four points for Alice's UUID and the custom-data marker on both the
withdrawn iron result and the released villager's offer. The Auto Trader
replacement fixture fills its four input slots with normal player deposits,
accepts only one of three additional marked diamonds, retains a different
marked two-item feeder stack while full, then accepts it after a withdrawal.
The final count is 66 withdrawn/retained player diamonds, two feeder
diamonds and 192 remaining bank diamonds. A utility regression separately
rechecks a full Breeder, Converter and manual Trader bank after an earlier
capacity observation and a save/reload, and retries after space opens.
These are authored checks, not a forced host CAS interleaving or executed
acceptance evidence.

The Auto Trader, Breeder, Incubator and Converter fixtures enable a nearly full receiving hopper
and immediately request a player withdrawal, then lock the hopper before
replacement. The final accounting does not depend on which destination
took the first output. This exercises overlapping opportunities through the
real host paths; the harness cannot force an exact simultaneous CAS
interleaving. Those fixtures remain unexecuted. The Incubator and Converter
retry the player output click after locking the hopper; the input clicks
still require a successful commit under ordinary scheduling. The capture journal protects the villager and capsule
across process termination. Station and unloaded UUID lifecycle checks remain,
along with real-client animations, sounds and station screens.

### Portable stations

The seven craftable station loot tables in the pinned 1.1.49 release use
`easy_villagers:copy_block_entity`. The port packs the pre-break block entity
into the rolled station item, including residents, inventories and progress.
Normal placement restores it at the new position. If the full snapshot exceeds
the host's saved-stack limit, the station and its contents drop as separate
items. The Inventory Viewer uses separate contents drops when its block drops.
Creative destruction and replacements that request no loot produce no drops.

### Managed station screens

With the companion, empty-hand use opens the station's input and output banks for the Trader, Breeder, Incubator, Converter, Farmer and Iron Farm. The Trader has previous, next and trade controls. Output slots are take-only, and each accepted player transfer journals the exact station and inventory images. Check a timed station while its screen stays open, then switch between offers and collect a Trader result. Resident, seed and workstation installation still use the station's block interactions.

The Auto Trader and utility banks offer their release layouts through the ordinary resource pack. The layout includes the live offer preview, exhausted-offer overlay and arrow buttons. The villager inventory viewer uses the release inventory layout. Texture files are resolved from the authorized local 1.1.49+26.3 JAR; optional layout titles retain the normal inventory title when the art is absent. The managed callbacks remain the authority for inputs, take-only results and offer selection.
