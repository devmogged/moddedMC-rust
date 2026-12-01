# Recruits 1.15.2 native port — integration handoff

Upstream reference for the integration audit: `cache/recruits-1.15.2-src`,
the B18 / Piratestuff source project (Minecraft 1.21.1, NeoForge 21.1.219,
`mod_version=1.15.2`). Its `RELEASE_BINARY_SHA256.txt` records
`a09cbda1387cbb5bc7d527f0d84dce4ba994301692571eb83eaa4ded1f63c3fa`
for `recruits-1.21.1-1.15.2-Piratestuff.jar`; the binary itself was not
located in the local cache for independent hashing. No licensed Java source
or art is redistributed.

The source module contains:

- `src/model.rs`: all 12 active upstream entity IDs; six worksite IDs;
  source default emerald hire prices; versioned binary record (`RC\x04`,
  85-byte base + bounded original villager NBT + six length-prefixed equipment
  slots + two fractional needs bytes). Version-2 and version-3 records remain
  readable with zero fractional parts. Owner/group, movement/combat
  states, anchor, XP/levels, kills, morale, hunger, upkeep, banner color and
  complete item-stack NBT persist through restart. Known-invalid versions,
  enums, coordinates, equipment lengths and record lengths fail closed.
- `src/lib.rs`: 12 `moddedmc:mobs` custom type definitions sharing a stock
  vanilla villager carrier, per-type right-click and death callbacks, four
  goal kinds, six custom stock fletching-table worksite blocks, single block-use
  callback. Uses only versioned API interfaces.
- `src/units.rs`: loaded adult/occupancy checks; emerald-priced worksite
  conscription; source NBT transfer and rollback on ordinary failures;
  owner-only direct orders, aggression, group horn/bell, banner group
  assignment, map/compass, feed/heal, emerald wages, dismissal with preserved
  original villager restoration, death salvage, six persistent equipment slots
  with owner-only handoff and vanilla armor/toughness attributes. Native `/recruits` commands
  offer loaded-96-block army status, follow/hold/return/wander/protect/work,
  aggression choices and optional `<color>` group order, each entity checked
  against the invoking player's server UUID. No global unloaded army claim.
- `src/ai.rs`: source-order-driven patrol/hold/follow/return/protect,
  owner lookup, stable ring formation, hostile mob targeting with player and
  friendly-fire refusal, native melee attack with cooldown, eye-level line of
  sight and ballistic attacks for equipped Bowman/Crossbowman/Nomad using
  the source's ranged engagement limits, and equipment-derived armor
  attributes.
- `src/ranged.rs`: controlled arrow entities, source launch speeds and base
  elevation, gravity, drag, swept block/entity collision, friendly interception,
  shooter-attributed arrow damage and kill credit. Bow draw and recovery
  intervals vary with distance; crossbow reload and aim use 80 ticks combined.
  Default unlimited ammo matches upstream; configurable
  ammunition, exact damage, charge stages and recovery are pending.
- `resources/data/recruits/recipe/*.json`: six stock-client fallback
  profession table recipes. Unlike the source's merchant trade registration,
  recipes are an explicit compatibility approximation and not exact GUI parity.
- `fixtures/*.txt`: real stock-client survivor conscription and disband,
  two-player owner authorization, and crash-after-save survival checkpoint,
  with force-loaded regions and entity readiness probes.
  Runnable copies are registered under `tests/scenarios/recruits-*.txt`.

## Next validation gates

Wave 1 targeted validation uses the shared build lock:

```powershell
 cargo test -p recruits
 cargo clippy -p recruits --all-targets -- -D warnings
```

Packaging and runtime scenarios are coordinator-only gates:

```powershell
scripts/scenario.ps1 -Scenario mods/recruits/fixtures/conscription-survival.txt -RunDir run/recruits-conscription -Fresh -Port 25721 -Keep
scripts/scenario.ps1 -Scenario mods/recruits/fixtures/hiring-and-orders-multiplayer.txt -RunDir run/recruits-multiplayer -Fresh -Port 25722 -Keep
scripts/scenario.ps1 -Scenario mods/recruits/fixtures/recruit-crash-checkpoint.txt -RunDir run/recruits-crash -Fresh -Port 25723 -Keep
```

Inspect exit status, console logs and entity UUID/owner evidence. A bot
exercises protocol behavior but is not a graphical-client rendering proof.
Do not report any tests run until their actual output is inspected.

## Known host work for prime

1. Add **entity/player durable transfer transaction journal** to make
   conscription, dismissal and payment crash-atomic across saves. The mod's
   synchronous spawn→state→discard→emerald-shrink still has a crash window.
2. Extend ballistic combat with target leads, exact range/accuracy/damage,
   configurable ammunition consumption and recoverable arrows; add **mounted
   entity/rider movement** for horsemen and siege operation. Controlled arrows
   and friendly interception use the existing host interfaces.
3. Expose **host player/faction/party permissions** before permitting PvP and
   source raid diplomacy; currently player targets are rejected.
4. Add generic **villager trade generation and registration**, unlock new
   source profession worksite sales and native recruitment UI.
5. Add **durable player-to-mob equipment transactions**, visible armor/weapon
   rendering, armor/shield durability and blocking and the source's 15-slot recruit
   inventory. The six equipment slots and armor/weapon gameplay values now
   persist in mob state; the held-stack handoff still needs the host journal
   to be crash-atomic.
6. Add **army-wide ownership and population ledger** across unloaded chunks,
   dimensions and reconnections for max 100 units/account, squad groups,
   diplomacy and UI commands. Nearby loaded UUID queries alone are incomplete.
7. The current host storage API already rejects villagers with passengers or
   a vehicle and refuses UUID collisions during restore. Cross-dimensional
   capture policy and durable entity/player transfer recovery still need
   explicit host support before final source-fidelity acceptance.

## Integration audit: movement, combat and persistence

- `AbstractRecruitEntity.shouldAttackOnNeutral` allows monsters; the port
  searches visible monsters in neutral mode, while passive never attacks.
  `RecruitRangedBowAttackGoal` and `RecruitMeleeAttackGoal` drop blocked
  targets instead of pursuing them. The collision check remains a conservative
  cell-based approximation to the source's ray. Source
  `AbstractRecruitEntity.searchForTargetsSync` (291–305) inflates the recruit
  box by 40 blocks; the port now searches that area rather than 18 blocks.
  Idle scans run every 20 ticks and engaged scans every 60, staggered by
  entity ID (135–142, 244–305). Selection mixes entity ID and tick to choose
  among the nearest ten eligible visible targets. An empty scan retains a
  valid current target; idle retaliation still takes priority. The guard
  also clears invalid targets and checks visibility every ten phased ticks.
  The 256-entity query cap, conservative visibility filter during acquisition
  and deterministic choice instead of Java's random stream remain differences.
  The three combat-history goals use independent consumed hit timestamps in
  source priority order (AbstractRecruitEntity 368–371,
  RecruitOwnerHurtByTargetGoal 22–44, RecruitHurtByTargetGoal 25–50,
  RecruitOwnerHurtTargetGoal 22–44). Idle scans now also assist when the
  owner attacks an eligible target. The existing CombatHistory and GameTime
  extensions provide a common clock; history older than 100 ticks is
  rejected to avoid reacquiring stale outgoing hits after load. A hit is
  consumed only after target assignment succeeds, with range and visibility
  checks and the same passive/ownership/friendly restrictions as area scans.
  A successful self-hurt response alerts idle, owned recruits of the same
  runtime class or a subclass, within the source's horizontal follow range
  and 16-block vertical inflation (`RecruitHurtByTargetGoal` 35–82 and
  `AbstractRecruitEntity` 370). The subtype mapping includes Bowman-derived
  companions and Nomad, and Shieldman's Horseman subclass. Recipients retain
  the port's nonpassive, range, visibility and protected-target restrictions;
  the query remains limited to 256 loaded IDs. Owner-hurt and owner-attack
  responses do not propagate. Immediate preemption of active targets and
  the source's longer unseen retaliation memory remain unimplemented.
  Model regressions distinguish three different attackers and the asymmetric
  subtype/ownership boundary. `recruits-retaliation-priority.txt` and its
  matching fixture issue all three native attributed damage commands while
  frozen and check which enemy takes damage after a short tick step. The
  fixture is unexecuted; native history, frozen commands, tick phasing and
  actual alert propagation require integrated runtime checks.
  The default target blacklist (config 95–96) excludes creepers, ghasts,
  endermen, zombified piglins, corpses and armor stands. Ranged goals stop
  below 5 blocks, approach at squared distance 3500, drop at 4500
  (BowmanEntity 92–98; RecruitRangedBowAttackGoal 107–156;
  RecruitRangedCrossbowAttackGoal 93–112). Melee retains a 2.5-block
  reach approximation and uses class follow range for engagement retention.
  Bow first draw takes 20 ticks; repeat interval includes the draw plus
  floor(10 + distance / 44 * 10). Crossbow reload and aim each take 40 ticks
  (CrossbowWeapon 44–46; crossbow goal 172–230). Transient draw state
  resets on target/weapon changes or goal stop. Stage transitions, actual
  charged stacks and bow retreat/formation navigation still differ.
  Bow and crossbow aim now use the release's separate squared-range height
  corrections, bow speed boosts, integer angle jitter and morale-dependent
  triangular spread (IRangedRecruit 12–93, BowmanEntity 171–183,
  CrossbowWeapon 81–100). A per-shot seed replaces Java's random stream;
  exact launch physics, damage and moving-target results require live comparison.
  The LOS fixture adds a lone blacklisted creeper
  and a target beyond the former scan range, with a held position assertion.
  Timing and range regressions are authored but not executed.
- `RecruitEvents.canAttackRecruit` protects same-owner and same-group units.
  The port enforces both, including when a controlled arrow hits an entity
  other than its intended target. Ordinary unaffiliated villager cover remains
  a stricter policy than the release's team-based impact permission.
  Foreign-unit raid-only targeting and unconditional player protection remain
  deliberate restrictions until faction diplomacy is available.
- `RecruitFollowOwnerGoal` uses squared start/stop distances 9 and 7 and
  rejects spectators. `RecruitWanderGoal` records its current origin on start,
  uses a 20-block land restriction and chooses new destinations every 200–249
  ticks. The port retains a separate transient wander origin and the saved
  hold/return anchor. Its deterministic planar destinations are a fallback
  for the source's terrain-aware random positions, and the 1.5-block hold
  tolerance remains wider than the source's 0.3 squared distance threshold.
- `AbstractRecruitEntity.setFollowState` (993–1038) distinguishes holding
  the recruit's current position (2), keeping a saved hold position (3)
  and holding the owner's location (4). `CommandEvents.onMovementCommand`
  (106–132) avoids resetting a repeated state-2 order. Native hold now
  preserves its anchor on repeated orders; holdhere explicitly sets the
  owner's location. The follow-and-rehire scenario checks both after forced
  displacement. Static review only in this wave; compile and live gates pending.
- `AbstractRecruitEntity.hire` (1322–1337) assigns a group only if one was
  selected; `MessageApplyNoGroup.executeServerSide` clears group membership.
  New recruits now start unassigned, legacy default owner-UUID groups are
  accepted as unassigned, and sneak-banner clears membership. Group filters
  independently require the invoking owner UUID. The multiplayer regression
  assigns both owners' recruits to red, verifies separate counts and orders,
  and checks Bob's membership after reconnect. Arbitrary named groups,
  membership redirects and offline ownership transfer remain dependent on
  the upstream-style persistent group ledger (see host work above).
- Equipment records encode full stack NBT, not just armor values; their six
  slots and original-villager snapshot fit within the 64 KiB host state limit
  (60,000 + 6 × 512 + 99 bytes). The crash scenario now verifies an equipped
  item with a damage component can be returned intact after reloading.
- Survival intervals: `RecruitEatGoal.canUse` (25–36) updates morale every
  1,200 ticks before hunger, which it updates every 20 ticks.
  `AbstractRecruitEntity.updateMorale` (1509–1532) subtracts two for
  owned starving units (hunger <= 1), one for owned unsaturated units
  above morale 35, and adds two below morale 65 when saturated (hunger >= 90)
  or health is at least 85% of maximum. The port now applies the independent
  conditions against the original morale and clamps the result. Integer
  hunger and morale now retain sixtieths of a point. Hunger drains by one
  or two sixtieths every 20 loaded ticks according to the current order;
  morale is evaluated every 1,200 ticks before the corresponding hunger
  step. The v4 record appends fractional bytes without moving existing
  fields; v2/v3 are decoded as whole points. Successful melee hits apply
  0.1 hunger drain and 0.25 morale gain (1420–1430). The stock-client
  feeding shortcut uses `needsToEat` (1604–1612), saturation healing,
  five times nutrition plus saturation below hunger 90, and +2.5 morale
  (`RecruitEatGoal.start/stop`, 79–102). Default bread (5, 6.0) and
  cooked beef (8, 12.8) values were checked in the existing host's
  `assets/items.json`. The existing item-stack component extension now
  reads effective FOOD values (defaults and stack patches), with finite
  nonnegative validation and rounded sixtieths for hunger. Zero saturation
  consumes food without requesting a zero-point native heal. This is immediate
  hand feeding rather than the source inventory-driven animation; autonomous
  food pickup/upkeep, consumable remainders and status effects remain gaps. Needs also tick for
  unowned recruits; only owned units acquire combat targets in the port.
  Natural healing follows `AbstractRecruitEntity.tick` (232–234):
  0.02 HP each loaded AI tick when hunger is at least 70 and health is
  below maximum. Healing on entities with disabled AI still needs a host
  lifecycle callback. The more
  frequent state writes require integrated performance validation. Model
  regressions cover fractional persistence, migration, thresholds, food
  effects and invalid tails; execution remains pending. Starvation
  damage remains disabled by the pinned default.
  The dedicated feeding-survival scenario exercises two survival players,
  refusal at high health, foreign-owner refusal at low health, bread and
  cooked-beef consumption with a saturation override, zero-saturation apple
  consumption without healing, then restart and health,
  inventory and RC4 needs probes. It freezes regeneration while observing
  healing and never writes the recruit's state. The live tail-byte checks
  establish bounded fractions before/after restart; exact fractional
  roundtrip and low-hunger nutrition are separately covered by model tests.
  This scenario requires integrated validation of frozen mob interactions
  and healing; no runtime pass is claimed.
- Combat progression: `AbstractRecruitEntity.doHurtTarget` (1420–1430)
  grants one XP per melee attack, `RecruitEvents` (309–316) grants two
  for an allowed projectile impact, and `killedEntity` (1806–1846)
  grants five plus target-specific bonuses and morale. The port now
  awards XP on successful native melee attacks and allowed projectile
  impacts with a resolved damage operation, plus confirmed kills
  (ordinary, raider, wither and dragon). Each XP check resets the counter
  at 250, caps the level at 20 and grants five morale and a ten-point
  heal, including at cap (1630–1643; config 150–164).
  Source attribute modifiers, price recalculation and failed native melee
  attacks are not replicated. Kill credit still requires a loaded target whose dead
  state can be observed. Model regressions cover nonlethal XP, kill
  classes, overflow reset, cap behavior and reaching promotion eligibility.
  Compile, scenario and real-client acceptance remain pending.
- `RecruitInventoryMenu` (70-118) delegates main-hand acceptance to the
  class's `canHoldItem`. `RecruitEntity` (94-96),
  `RecruitShieldmanEntity` (84-86), `BowmanEntity` (140-142) and
  `CrossBowmanEntity` (148-150) distinguish permitted weapons.
  The vanilla subset now rejects incompatible swaps before consuming items.
  Only the actual class/weapon pair enables a ranged goal; a bow or crossbow
  no longer adds melee damage. Multiplayer coverage checks refusal, an axe
  swap on an archer, and the returned axe's damage component after restart.
  The existing `moddedmc:item_stacks.damage` extension applies one native
  durability point on successful melee hits and launched arrows
  (AbstractRecruitEntity 1747–1760, BowmanEntity 194–195, CrossbowWeapon
  152–159), honoring native Unbreaking and break behavior. Empty output
  clears the saved main hand, and oversized or refused stack results retain
  the previous stack. The source also wears melee weapons on unsuccessful
  native attacks; the port retains the successful-hit boundary. The LOS
  fixture checks the returned bow has wear; promotion checks the sword's
  six-hit damage increment after reload. The weapon-wear fixture checks a
  single hit with Unbreaking III returns a sword with damage 7 or 8 and
  unchanged enchantment/custom data, then one hit with an unenchanted iron
  sword at damage 249 breaks it. A restart and replacement must not return
  the broken sword. These scenarios are authored and unexecuted; accepting
  either legal Unbreaking result avoids a probabilistic assertion, but does
  not independently prove the enchantment's statistical effect.
  Automatic weapon switching in `RecruitMeleeAttackGoal` (78-94) still
  needs the remaining recruit inventory slots.
- `recruits-crossbow-elevated.txt` and its fixture exercise an eight-emerald
  Crossbowman hire, held position, elevated target protected by a collision
  wall for longer than the reload/aim cycle, damage after wall removal, and
  return of the worn crossbow when equipping an axe. Source:
  `RecruitRangedCrossbowAttackGoal` (93-112, 172-230) and `IRangedRecruit`
  (40-72). The scenario is authored, not executed; exact shot timing and
  height-dependent hit behavior still require integrated validation.
- Companion promotion: `RecruitEvents.promoteRecruit` (64-100) replaces
  the entity and `ICompanion.applyRecruitValues` (43-84) carries ownership,
  progression, orders, inventory and group, restores health and adds 20
  morale. `RecruitInventoryScreen` (113, 305-350) opens promotion at level 3;
  `PromoteScreen` (113-117) also requires level 5 for patrol leader and
  compatible external mods for siege engineer and captain. The native
  command implements messenger/scout/patrol-leader class replacement
  with owner, level, single nearby target and mount checks; its record
  roundtrip test covers preserved fields and rejection. The multiplayer
  scenario verifies under-level and foreign-only selection refusal.
  The dedicated `recruits-companion-promotion.txt` scenario and identical
  fixture now exercise the positive path: recruit in survival, reject
  early promotion, earn six actual Wither kills (source 104 XP each)
  with one-health, no-AI targets, then promote at level 3. It verifies
  exact replacement counts, group, kills, level, order, aggression,
  recovery from damage, armor, anchor navigation after restart, return
  of a damaged equipment stack and restoration of the original villager.
  State offsets are read-only RC v3/v4 probes; no direct XP or state mutation.
  This is an unexecuted host acceptance fixture, not a runtime pass.
  Spawn initialization precedes original removal, with ordinary rollback;
  crash-atomic replacement needs the generic entity transaction journal.
  Destination class attributes are used rather than copying arbitrary
  upstream attributes; naming and job-specific mission behavior remain
  unimplemented. Siege engineer/captain remain gated on their integrations.
  `work` now rejects explicitly instead of setting an inactive order.
- Reproduction of the generic save barrier issue: on the integration base
  `14e55057`, `recruits-recruit-crash-checkpoint.txt` confirmed recruitment,
  emerald deduction and armor 6 before `save-all flush`. It immediately
  crashed on the success message; after restart the player's payment was
  saved but `/recruits status` returned zero and no recruit was found.
  In the reproduced engine checkout, `crates/pumpkin-core/src/command/commands/saveall.rs:64-67`
  registers ordinary and flush forms with the same executor;
  `crates/pumpkin-core/src/server/mod.rs:701-729` calls `world.save()`;
  `crates/pumpkin-core/src/world/mod.rs:8794-8833` snapshots dirty entity
  records, sets `should_save` and notifies the asynchronous scheduler.
  The flush executor must await successful durable writes of the entity
  regions (as well as player and chunk data) before sending the success
  reply. A scheduler notification or snapshot alone is insufficient.
  The success reply does not prove that barrier was reached. Fix and verify
  that generic durability barrier before declaring crash recovery complete;
  do not add a delay before the crash in the scenario.

Keep the module's Rust source and fixtures independent from unrelated
workers; do not edit shared host code from this scope. Report exact Cargo
error outputs to prime rather than assuming absent gates are code failures.
