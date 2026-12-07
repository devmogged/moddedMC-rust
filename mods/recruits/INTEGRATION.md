# Recruits 1.15.2 native port — integration handoff

Upstream reference for the integration audit: `cache/recruits-1.15.2-src`,
the B18 / Piratestuff source project (Minecraft 1.21.1, NeoForge 21.1.219,
`mod_version=1.15.2`). Its `RELEASE_BINARY_SHA256.txt` records
`a09cbda1387cbb5bc7d527f0d84dce4ba994301692571eb83eaa4ded1f63c3fa`
for `recruits-1.21.1-1.15.2-Piratestuff.jar`; the binary itself was not
located in the local cache for independent hashing. No licensed Java source
or art is redistributed.

The source module contains:

- Tagged recruit spawn eggs restore hunger in sixtieths and morale in quarters,
  preserving fractional values through the native record. The tagged inventory
  starts empty; armor overlay entries resolve the actual equipment slot,
  and empty entries do not erase occupied `Items` slots,
  while explicit empty hand entries do (`RecruitsSpawnEgg.java:115–116,187–211`).
  Untagged eggs keep the normal starting equipment. Unit regression coverage
  exercises legacy `EntityTag` restoration and the persistent record.
  The stock-client operator command `/recruits admin debugManager writeSpawnEgg <recruit>`
  copies the six supported soldier classes within the source's 64-block query
  into an empty selected hand. It preserves native fields represented by
  `EntityTag` and does not remove the original recruit. Extra native reserves
  that cannot fit the source's nine reserve slots are rejected rather than lost.
  Generated eggs use the stock carrier ID in `minecraft:entity_data` because
  the native typed component codec rejects custom entity IDs. The original
  recruit class is retained in `RecruitsType`; legacy source `id` is still
  accepted by the restoration path when supplied as raw NBT.
  Custom client appearance and transient AI flags are not represented.
  The optional native sound profile uses the source's default villager hurt
  and death cues at 0.4 volume, and selects the shield block cue when the
  carrier is blocking (AbstractRecruitEntity.java:739–751). Passive ambient
  chatter is muted and terrain-dependent footsteps remain native. The
  non-villager appearance option still needs client presentation.
  The optional `corpse:mob_death` v1 provider receives the recruit's complete
  equipment and reserves, plus valid saved conscript inventory and modern
  carrier equipment as overflow. Empty entries are excluded, and modern
  equipment takes precedence over legacy armor/hand lists. With the provider
  unavailable, disabled by `CompatCorpseMod`, or declining custody, the
  same inventory falls back to ordinary gamerule-controlled drops.

Special class audit: the pinned `ModEntityTypes.java:101–118` comments out
both assassin registrations. The twelve active IDs therefore remain
unchanged. Companion direct-hire prices use the noble trade registry
(messenger/scout 32, siege engineer 48); the noble's non-hireable stored
cost is 64 and its initial equipment follows the shieldman table.

- `src/special.rs`: stock-client scout and messenger commands; RC version 9
  persists bounded mission payloads, the optional move target and countdown.
  Scouts scan a loaded 200-block box every 1,200 ticks, report visible players
  and aggregate troops by owner/team, and exclude friendly owners/groups/teams.
  Reports share combat's faction, treaty and aggression policy, including
  Neutral enemy factions, and use faction names for player reports. Scouts
  do not inherit the upstream AbstractChunkLoaderEntity; messenger and leader
  chunk tickets are described below. Messenger missions wait ten seconds, use loaded safe
  landing columns and then path to the recipient, notify and sound the second
  vanilla goat-horn variant once, and wait 75
  seconds for acknowledgement. Arrival and return use squared-distance
  thresholds 60 and 50, with five seconds before return travel. Timeout and
  cancellation return without parcel delivery. Active
  messengers cannot fight or take damage and ordinary movement orders skip them.
  Mission subtype 2 adds persistent arrival/return phases and treaty payloads
  while decoding the older subtype 1. Owner sneak-click atomically swaps the
  held stack with the idle messenger main hand. Recipient interaction delivers
  the item or retains it on host refusal. Opening the response screen
  extends the first 75-second wait to five minutes once. The phase and
  countdown survive reload. Responses check the live recipient, messenger
  identity, ownership epoch, distance and screen token. The host journals
  the response, exact parcel credit or overflow, and treaty together.
  With chunk loading enabled,
  messengers keep their current chunk active. The Java teleport selects a
  landing in the messenger's current world, and the port keeps that behavior.

- `src/noble.rs`: four trade specialization tables and tier unlocks from
  `RecruitsHireTradesRegistry.java:36–74`. RC version 10 preserves the noble's
  level, progress, bounded stock, restock countdown and optional patrol state.
  A stock-client command selects an unlocked offer for the invoking player
  and expires after 60 seconds. The subsequent held-currency interaction
  rechecks stock and journals payment, stock, optional villager retirement,
  recruit publication and the population ledger together.
  The default `NobleVillagerNeedsVillagers=true` policy retains two adult
  villagers by requiring at least three within 32 blocks. The alternate
  no-villager setting spawns at the buyer, and optional banner color selects
  an owner-scoped group. Both hire paths follow the owner and grant companions
  four recruit XP levels. Recruit XP levels grant nobles 20 trader progress;
  offer selection and purchase check the noble's team embargo. Nobles without
  a combat target sleep in free beds at night using native bed occupancy.
  A successful sleep rolls 1–3 uses per offer, capped by capacity, and starts
  a 60-second sleep cooldown. Regular restocks also start the sleep cooldown.
  Sleeping leaves the separate ten-minute countdown running. Both countdowns
  persist, and older records infer their initial sleep cooldown from the
  time left before the next regular restock.
  A night-time MOVE/LOOK goal queries loaded bed POIs in the source's
  50 by 13 by 50 search box and paths to the farthest reachable free bed.
  Unavailable, occupied or blocked destinations are skipped. Native bed
  occupancy remains authoritative, and the noble walks into native sleep
  range before restocking. Sleep heals at the source rate, and each 100
  sleeping ticks below 60 morale restores one quarter point. Combat interrupts
  rest. Specialization, starting
  stock and separate capacity increases now use the world gameplay RNG.
  Each offer rolls independently in the source's 2-4 range.

- Cavalry: `HorsemanEntity.java:118-166` and `NomadEntity.java:117-166`
  provision a saddled mount once and remember its UUID. The port provisions
  a native tamed and saddled horse or desert camel and steers its ground
  navigation. Desert horsemen choose camels one time in two and nomads one
  time in three. Wander-mode charges require clear space at the target,
  and nomad circles use the target's elevation. Charges knock back eligible
  enemies and clear leaves at a stalled mount's feet when mob griefing and
  territory permissions allow it. With the Siege Weapons package installed,
  siege engineers can mount their owner's catapult or ballista, drive toward
  movement orders, crank the weapon and fire a loaded round at an eligible
  target or strategic-fire position. The mounted engineer can reload a drawn
  weapon and repair a damaged machine with an iron nugget and a plank.
  Each supply debit and machine update share the persisted seat root.

- `src/model.rs`: all 12 active upstream entity IDs; six worksite IDs;
  source default emerald hire prices; versioned binary record (`RC\x06`,
  85-byte base + bounded original villager NBT + six length-prefixed equipment
  slots; version 4 adds one byte for the plain-arrow reserve, version 5 adds
  fractional hunger and morale bytes; version 6 stores hunger in sixtieths
  instead of tenths; version 7 adds a separate 12-byte active move destination).
  Versions 2–6 remain readable; records without a move retain version 6.
  Owner/group, movement/combat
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
  with owner-only handoff and vanilla armor/toughness attributes. Main-hand
  attacks and accepted armor-applicable hits wear the persisted stacks through
  the host item-damage operation; broken equipment is removed. See
  AbstractRecruitEntity.java:1420–1430,1685–1760, BowmanEntity.java:195 and
  CrossbowWeapon.java:159. Native `/recruits` commands
  offer loaded-96-block army status, follow/hold/hold-here/return/wander/protect/work,
  aggression choices, forward/backward and optional `<color>` group order, each entity checked
  against the invoking player's server UUID. Group orders also use the
  saved roster for previously observed recruits.
  `/recruits group <color> ungroup` clears the selected nearby owned units'
  group UUID and banner color without changing ownership or orders
  (MessageApplyNoGroup.java:41–48). The port retains its loaded 96-block
  command scope and per-unit ownership checks.
  `/recruits group <color> assign` assigns all nearby owned units to the
  destination banner group, regardless of previous membership, preserving
  their orders (MessageAssignNearbyRecruitsInGroup.java:39–43,50–60).
  `/recruits group <color> disband` dismisses the selected owned members
  through the individual dismissal path
  (MessageDisbandGroup.java:44–55; AbstractRecruitEntity.java:2046–2047).
  The `disband-keep-team` variant preserves the current faction through
  the same retained-faction state as payroll dismissal. Dead units are
  excluded before applying group orders. Unloaded members consume the
  dismissal request when their chunk returns and their ownership still matches.
  Entering Raid through an army aggression command or direct interaction
  switches to Wander and cancels active movement, preserving the saved hold
  post (`AbstractRecruitEntity.java:948–961,977–984`; `CommandEvents.java:319–345`).
  Entering `hold` (including via the group bell) records each recruit's own post,
  while `hold-here` records the invoking player's position. Repeating an active
  `hold` preserves the saved post; `hold-here` can refresh it because the source
  converts state 4 to 3 (`CommandEvents.java:115–127`;
  `AbstractRecruitEntity.java:1007–1029`, Recruits 1.15.2). Army movement orders
  clear the current combat target and native retaliation memory after saving
  the new order. Normal target acquisition can resume afterward. See `CommandEvents.java:61–67,115–127,183–190`.
  Forward/backward shift each unit's saved hold post ten blocks along the
  player's look vector, using the unit's current position and world surface
  height when any of the three destination blocks is not air. The lookup
  truncates coordinates toward zero, preserving fractional horizontal posts.
  Unavailable or obstructed fallback cells leave the unit unchanged.
  Successful orders cancel forced upkeep and reset its cooldown.
  Explicit advance, face and stationary formation posts use the source's
  state 3 (the port's settled HoldHere), rather than the slower hunger
  consumption of state 2.
  Mounted siege engineers advance 20 blocks and Small Ships captains advance
  25 blocks. Both steer their mounted vehicle during face orders
  (`CommandEvents.java:147–175,201–205`; `FormationUtils.java:681–694`).
  Explicit `/recruits formation <line|square|triangle|wedge|hollow-circle|hollow-square|v|circle|column>`
  and `/recruits group <color> formation <layout>` hold owned loaded units in
  the release's eight normal-spacing layouts around the commander's position
  and yaw (CommandEvents.java:65–67,210–238; FormationUtils.java:37–554,681–694).
  Line, square and column use the source's integer block coordinates;
  the other layouts retain fractional horizontal offsets. The V layout
  retains the source's overlapping apex slots; hollow square has no slots
  below four members. Non-V layouts reuse each recruit's remembered slot
  index (state v24), falling back to the first free slot in stable UUID order
  when a slot is occupied or out of range. The V layout uses list order and
  leaves remembered indices untouched. Selection uses the owner's bounding
  box inflated by 100 blocks and excludes dead recruits; ownership, group
  and live entity identity are rechecked before applying each slot.
  Blocked columns use the existing collision-free surface fallback.
  The parallel `formation-tight <layout>` command (including group selection)
  halves the layout's spacing before block alignment and surface resolution
  (CommandEvents.java:207–234; FormationUtils.java:41–55,129–132,204–209,
  274–285,337–355,425–431,504–509). The `formation-follow` and
  `formation-follow-tight` commands assign persistent local offsets and
  resolve them against the owner's live position and yaw, using loaded
  collision-free columns and the existing follow navigation goal
  (MessageFormationFollowMovement, MessageSaveFormationFollowMovement).
  Membership is selected at command time; ordinary movement releases the
  active offset while retaining the remembered index for later formations.
  Stationary centers persist per commander and dimension. The
  `formation-hold`, `formation-face`, `formation-forward`,
  `formation-backward` and `formation-move` commands choose the
  recruits' median, rotate around the saved center, shift the saved center,
  or place the formation using the commander's server-side look ray.
  Group selection and tight spacing apply to each command.
  `protect-entity <target>` selects a living entity by server-side UUID,
  follows its live position and defends against eligible attackers;
  mount/dismount use native non-forced riding and a persisted ten-second
  mount attempt within 32 blocks (RecruitProtectEntityGoal,
  RecruitMountEntityGoal, MessageMountEntity, MessageDismount).
  The stock commands support owned recruits and vanilla mount types. A saved
  mount UUID (record v25) survives mounting, movement orders and reload.
  `/recruits remount` and its group variant reuse the remembered UUID with the
  same ownership, range and mount whitelist checks as explicit mounting.
  As in AbstractRecruitEntity.canMountEntity, native abstract horses are
  eligible even outside the whitelist, as are an owner's siege machines for
  siege engineers and supported ships for captains. Other ship crew still
  require a whitelisted vessel with a staffed helm. Cavalry classification
  uses the native horse predicate rather than the spelling of an entity ID.
  Dismounting an actual rider keeps its UUID; cancelling a pending mount while
  unmounted clears it (CommandEvents.java:669–684, AbstractRecruitEntity.java:
  2106–2115). Ownership changes clear the old mount selection.
  Deliberate dismounts also prevent incidental riding for the source's 180
  ticks; explicit accepted mount orders cancel this transient cooldown.
  The protect order checks its target's vehicle every second, approaches and
  boards eligible boats (including admitted Small Ships seats), and disembarks
  when the target does. Mounted equines board as a unit with their riders;
  captains already aboard a boat retain their helm. Deliberate dismount
  cooldowns suppress automatic boarding. Collision-triggered jump requests use
  the native mob jump controller during protection. Custom vehicles use their
  native admitted seat and movement rules rather than a Java addon controller.
  A protected rider entering a non-boat vehicle does not count as disembarking
  on land and therefore does not cause automatic boat dismounting.
  If a guard observes the protected entity dead while it is loaded, it clears
  the protection order, holds its current position and notifies the owner.
  Missing targets remain eligible for protection after reload or reconnect;
  army companions still use roster reconciliation to release their assignment.
  `tests/scenarios/recruits-protect-death-and-equine.txt` passed on the rebuilt
  package: a recruit mounts a native skeleton horse outside the default
  whitelist, then observes the death of a new protection target and reports
  it to the owner even during the deliberate-dismount cooldown.
  The live protect-boat scenario verifies boarding the free seat in an occupied
  vanilla boat, automatic disembarking and reboarding, and resumed boarding
  after a server restart.
  `tests/scenarios/recruits-protect-boat-transfer.txt` also passed against the
  rebuilt round-five package: transfer from oak to birch boats, skip the
  unlisted chest boat, deliberate dismount, automatic reboarding after 240
  sprinted ticks, and automatic disembark when the protected rider leaves.
  `formation-hold` and `formation-hold-tight` persist each unit's post and
  prevent melee pursuit beyond weapon reach. The same setting survives a
  queued order for an unloaded group member. Normal movement orders clear it.
  `/recruits move` and `/recruits group <color> move` select the first
  block outline or intersected fluid shape within 100 blocks of the owner's eyes.
  The first hit wins; a miss leaves orders
  unchanged. The destination persists separately from the previous hold post;
  recruits navigate toward it at speed 1.05, retry every ten ticks on foot
  and five ticks when mounted, relative
  to each recruit's goal start, and hold
  their actual arrival position once squared horizontal distance is below 10.
  Switching movement states or assigning a new face or formation post cancels the
  destination. Repeating Wander while moving preserves the destination because
  Move already sets movement state 0 (CommandEvents.java:103–107,137–141).
  Face and formation post changes cancel it (CommandEvents.java:246–250;
  FormationUtils.java:114–116; AbstractRecruitEntity.java:999–1003). See
  `CommandEvents.java:134–145,183–190`,
  `RecruitMoveToPosGoal.java:23–48` and
  `AbstractRecruitEntity.java:236–239,467–471,547–552,993–1035`.
  The source uses `player.pick(100, 1F, true)` (CommandEvents.java:134–145).
  The port uses the host outline-and-fluid ray, including non-colliding solid
  outlines, flowing and waterlogged fluid. Explicit movement yields while
  an assigned upkeep visit is due and resumes after it. Horizontal collisions
  request a jump through the native mob controller.
- `src/ai.rs`: source-order-driven patrol/hold/follow/return/protect,
  owner lookup, stable ring formation, hostile mob targeting with player and
  friendly-fire refusal, native melee attack with cooldown, eye-level line of
  sight and ballistic attacks for equipped Bowman/Crossbowman/Nomad at the
  current compatibility ranges (15/13/13 blocks), and equipment-derived armor
  attributes.
  The `/recruits face` and `/recruits group <color> face` orders refresh
  each owned recruit's current hold post and capture the issuing player's yaw.
  The guard applies body, head and entity yaw for 40 idle goal ticks, pausing
  while navigation is active; rotation is transient and does not survive
  restart (Recruits 1.15.2, `CommandEvents.java:241–258`,
  `AbstractRecruitEntity.java:192–198,260–267`). Formation face orders
  rotate around their saved center. An admitted captain or siege engineer
  also steers its vehicle during the face order.
- `src/ranged.rs`: controlled arrow entities, source launch speeds and base
  elevation, gravity, drag, swept block/entity collision, friendly interception,
  shooter-attributed arrow damage and kill credit. Crossbows use transient
  reload, aim and shoot stages. Damage uses the mob-arrow base and impact speed, including
  the source bowman/nomad base modifiers. Unlimited ammunition is the default.
  Set `"RangedRecruitsNeedArrowsToShoot": true` in the mod data directory's
  `server.json` to require arrows. Owners can supply plain arrows by using the
  stack on the recruit; the reserve survives saves and drops on death/dismissal.
  Bowman/crossbowman starter reserves follow the source's 24–55 arrow range.
  Infinity prevents bow consumption but does not bypass the empty-reserve gate.
  See RecruitsServerConfig.java:300–311, BowmanEntity.java:133–135,155–195,
  CrossbowWeapon.java:154–159, AbstractInventoryEntity.java:375–392 and
  RecruitsPatrolSpawn.java:572–575.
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

The focused bed and arrow scenarios passed on the server built from
`8a839da2d` with Pumpkin `5d64d2a98` and seed 451.

- [Noble bed navigation](../../tests/scenarios/recruits-noble-bed-navigation.txt)
  verified that the noble reached the far bed, occupied it at midnight and
  freed it at noon.
- [Recoverable arrow](../../tests/scenarios/recruits-recoverable-arrow.txt)
  verified one embedded spectral arrow after the shot and after reload,
  followed by survival pickup of the same one-item stack with its custom data.

## Known host work for prime

1. Standalone hiring journals the exact hand debit, mob state and population
   ledger. Worksite conversion journals the villager snapshot, payment,
   recruit publication and population ledger. Worksite dismissal journals
   restoration of the original villager UUID, population debit and equipment
   drops. Noble trades journal stock and the optional source villager alongside
   payment, recruit publication and population. Natural noble conversion uses
   the same root replacement. Run the forced-crash scenario before accepting
   runtime durability.
2. The crossbow charge goal updates a native main-hand mirror during loading,
   aiming and firing. Controlled arrows use the exact firing stack for
   native enchantment damage at the time of impact.
   BowmanEntity.java:185-190 and CrossbowWeapon.java:154-157 allow pickup
   only when ammunition is consumed. Recruits now hand a swept terrain hit
   to the native in-ground lifecycle with the exact consumed ammunition.
   A plain reserve or crossbow yields a plain arrow. Bowmen and nomads retain
   their tipped or spectral stack, including components. Unlimited and
   Infinity shots, entity hits and border hits cannot enter the pickup path.
   Embedded arrows use the host's ordinary pickup, persistence and despawn.
   Recruits reserve component-bearing and spectral or tipped ammunition
   in their general inventory alongside the legacy plain-arrow counter.
   Bows recover exactly one consumed arrow, including its components.
   The typed controlled spawn retains the ammunition and weapon stacks and
   runs native post-hit effects after recruit-friendly-fire admission.
   Equipped melee uses native target-sensitive enchantment damage, post-hit
   effects, and armor reduction from Breach. Mounted horsemen and nomads add
   twice their native movement delta to the current mount each guard tick,
   following their release's `aiStep`. Cavalry impact retains the source's
   fixed damage and knockback.
   A mounted engineer can reload owned siege
   weapons and repair them using supplies from the committed reserve.
3. Player incoming damage and recruit combat enforce saved treaties and team
   permissions. Significant allowed hits can declare war. Vanilla village
   trades check the player's embargo against the merchant's scoreboard team.
   The faction archive is authoritative. Disband tombstones remain saved until
   the native scoreboard deletion has been checkpointed; failed or unavailable
   checkpoints retry without permitting faction ID reuse. Active faction teams
   are reconciled from their saved members and settings after reload.
   `tests/scenarios/recruits-faction-restart.txt` passed: create and flush a
   faction, disband it, kill the server, restart, and recreate the same ID.
4. The existing villager trade registration supplies the six profession
   worksite offers when `ShouldProfessionBlocksTrade` is enabled. The native
   equipment menu edits six gear slots and nine reserve slots. The vanilla
   recruitment dialog shows the worksite and direct-hire requirements.
   Nobles open an offer dialog with current prices and stock. Choosing an
   offer rechecks stock, the embargo and the viewer's range before starting
   the same journaled held-payment flow as the command. The faction dialog
   (/recruits-faction screen) supports browsing, membership requests and
   approvals, roster removal, leadership transfer, confirmed departure or
   disbanding, diplomacy and treaty responses. Its companion text editor
   creates factions and updates the leader's display name, unit and team
   colors, unit limit, friendly fire, and held banner through the same
   permission and settlement path as the commands.
5. Main-hand gear and native bow/crossbow draw poses follow the recruit AI.
   The six equipped slots persist in mob state and the owner can edit them
   through a journaled stock inventory menu. Direct held-item exchanges,
   reserve supplies and prepaid wages use the same journal. The guarded
   equipment sync sends all four armor slots and shows a charged projectile on
   the main-hand mirror while the crossbow aims. Only the persisted recruit
   inventory supplies drops and ammunition. The companion adds a native
   humanoid armor layer to registered recruit carriers. Armor fit and bow
   and crossbow presentation still need an in-game check.
6. The save-global UUID ledger enforces the configured player and faction
   population caps across unloaded chunks. Hires, recruit transfers and
   dismissals commit ownership with the ledger. Saved group membership supports
   split and merge while a member is unloaded. Group movement, aggression,
   shield, ungroup, dismissal, entity protection, dismount and strategic-fire
   and remount orders can be queued for recorded members in the same dimension.
   Named and banner group formations assign slots across the loaded and saved
   roster. The hold center uses loaded recruits when present, then the saved
   formation center or the commander's position. Static posts still require
   loaded terrain. Remount resolves the recruit's remembered UUID through
   the normal mount goal, with its eligibility, proximity and retry checks.
7. The current host storage API already rejects villagers with passengers or
   a vehicle and refuses UUID collisions during restore. Cross-dimensional
   capture policy and durable entity/player transfer recovery still need
   explicit host support before final source-fidelity acceptance.

## Integration audit: movement, combat and persistence

- Melee uses the class base damage and the actual persisted main-hand item's
  effective damage and attack-speed modifiers, including component overrides.
  The modifier calculation respects main-hand slot groups and native operation
  order. Default bows, crossbows and empty hands grant
  no weapon bonus, including after a weapon breaks. The source delegates to
  native melee (AbstractRecruitEntity.java:1420–1430; RecruitEntity.java:49).
  Native melee supplies equipped-stack enchantment modifiers and post-hit
  effects and knockback. Newly spawned recruits roll the four source
  attribute bonuses independently. The attack bonus is applied in the same
  operation as the weapon's other base multipliers. Version 27 persists these
  rolls and older records keep their existing attributes.

- Melee attempts grant one XP even when damage is refused. Confirmed melee
  and controlled-arrow kills grant five XP and one morale point, with source
  bonuses for raiders, players, withers and ender dragons. Reaching the configured
  `RecruitsMaxXpForLevelUp` threshold (250 by default, integer 50–14530 in
  `server.json`, restart required) resets the
  counter, raises the level up to 20, restores five morale and heals ten
  health after state persistence, even at the level cap
  (RecruitsServerConfig.java:148–154; AbstractRecruitEntity.java:891–903,
  1421–1430,1626–1640,1806–1845). Saved XP remains readable after lowering the
  threshold; the next XP award checks the new threshold.
  Each attempted melee swing also costs 0.1 hunger and adds 0.25 morale,
  including failed damage attempts. Both fractions survive reloads
  (AbstractRecruitEntity.java:1425–1429). Level bonuses add two maximum
  health per advance; the first ten advances also add 0.03 attack damage,
  0.0012 knockback resistance and 0.0025 movement speed each. The bonuses
  derive from the persisted level and are reconciled through the existing
  attribute API before level-up healing and during the owned guard tick.
  This implements the cumulative intent of AbstractRecruitEntity.java:891–903,
  1433–1443; the source reuses modifier IDs, so literal duplicate-modifier
  behavior is not reproduced. Every completed XP threshold also increases
  the persisted hire cost, including at level 20: previous cost plus twice
  armor, truncated twice movement speed, four for the weapon, ten for an
  offhand shield and twice the new level
  (AbstractRecruitEntity.java:1630–1661). The calculation uses the port's
  saved equipment and class/level speed; native custom modifiers are not
  reproduced. Earned costs can exceed 1,453 and saturate at the saved u16
  record's limit. Dismissal of
  standalone recruits now retains the entity, equipment and experience,
  clears ownership, group and active movement, and recalculates the hire
  price using the same saved-state formula. They can be hired again after
  reload (AbstractRecruitEntity.java:860–889,1646–1661;
  MessageDisband.java:37). Worksite conscripts still restore their original
  villager as a stock-client compatibility rule. Unpaid dismissal may retain
  the former faction. Actual level advances from melee or arrow rewards play the vanilla
  player level-up and villager celebration sounds one block above the recruit,
  at volume 1 and independently sampled pitches from 0.8 to 1.2
  (upstream AbstractRecruitEntity.java:875–887,1660–1665).
  Capped XP thresholds still heal but do not play these sounds. The villager
  sound follows the stock carrier appearance and upstream client default.
  New recruits start at 50 morale and hiring preserves existing morale,
  including fractional progress after dismissal and reload
  (AbstractRecruitEntity.java:388,1305–1344).
  Ordinary new recruits also start at 50 hunger, preserving saved hunger
  through hiring and reload (upstream d9df864d, AbstractRecruitEntity.java:
  387,1103–1105,1305–1313). Natural patrols override initial hunger, morale,
  price, XP, level, equipment and arrow reserves as in RecruitsPatrolSpawn.

- `patrols.rs` implements the per-dimension recruit spawn timer, chance and
  vanilla patrol gamerule, loaded surface sampling and clearance checks,
  weighted group sizes and commander-led routes. Recruit state v8 saves
  the leader UUID in the group field, remaining despawn time and waypoint
  progress. Old state versions remain readable. Followers path toward the
  loaded commander, and native combat interrupts movement. Hiring clears
  the patrol state. The patrol guards use existing vanilla carrier equipment
  state. Caravan rolls also spawn seven civilian villagers and two wandering
  traders, with a persisted commander UUID and a native follow goal that
  resumes when the commander is loaded. Their villagers are excluded from
  automatic noble conversion. Four civilian escorts also lead two pack
  animals each (llamas, mules, horses, then mules). Native leashes, saddles,
  chests, strength-five llamas and randomized release cargo persist through
  vanilla entity saves. The live caravan restart scenario confirmed the
  seven civilian records, two traders, two chested strength-five llamas and
  four chested mules after a save and restart, and both horses before saving.

- `villages.rs` ports the automatic conversion paths in VillagerEvents.java
  and VillagerBecomeNobleGoal.java. It scans loaded entities near players
  once per second, deduplicates overlapping player areas, and uses serialized
  villager profession/age and explicit golem PlayerCreated data. Unemployed
  adults qualify after a UUID-staggered 1200–1799-tick delay, with seven
  villagers and no noble in a 100-block box. Timers restart on unload/restart.
  Natural golems are replaced by one weighted defender (or removed when
  more than one nearby recruit exists). The v20 record persists village-guard
  status and hiring clears it; guards defend against hostile mobs and
  survival/adventure players with native gossip reputation at most -100
  with a nearby villager (30 horizontal, 8 vertical scan around the guard).
  Existing hold-post limits and target retention rules still apply.
  The host compares the complete villager or native iron golem snapshot,
  then journals source retirement and defender or noble publication together.
  Player-created golems keep their native behavior. Noble inventories
  are preserved as death-salvage snapshots, not active native inventories.
  Noble conversion inherits native home and meeting-point memories when
  present; the native replacement transaction releases the old villager's
  POIs. Custom professions and exact entity-tick coverage remain open. The pinned
  upstream tree contains no recruitment camp structures, loot or generation
  implementation to port; do not invent camp assets. The existing manual
  worksite and noble-trade paths remain available.

- The optional pillager spawner has its own timer and weighted group
  composition. Natural spawns require a candidate outside two sections of
  occupied village POIs and are restricted to the vanilla overworld.
  Natural and commanded groups use native patrol spawn initialization and
  persist the target and raid eligibility on each member. The first pillager
  gets the leader flag and name. The state call preserves each member's
  spawn equipment, including loadouts supplied by the illager equipment hook.
  A rejected member is discarded. A rejected leader stops the spawn before the
  followers, horn, and player notification. Patrol movement and persistence
  still need integrated gameplay verification.

- New recruits use the six restart-time hire price settings in `server.json`:
  `RecruitCost`, `BowmanCost`, `CrossbowmanCost`, `ShieldmanCost`,
  `HorsemanCost` and `NomadCost` (integer 0–1453; omitted keys use class
  defaults). Worksite conversion and standalone hiring honor the initial
  price, including free hires; saved recruit prices remain authoritative.
  See RecruitsServerConfig.java:198–244, RecruitEntity.java:71,
  BowmanEntity.java:128, CrossBowmanEntity.java:129,
  RecruitShieldmanEntity.java:75, HorsemanEntity.java:109,
  NomadEntity.java:105 and AbstractRecruitEntity.java:447,521.
  Invalid configuration falls back to defaults. Paid clicks use the held
  currency first, then debit matching stacks elsewhere in the player's
  inventory in the same journal decision.

- Default starting equipment includes both upstream weapon variants for
  infantry (wooden or stone sword), shieldmen (stone sword or wooden axe)
  and horsemen (stone or iron sword), with shields for the latter two
  (`RecruitsServerConfig.java:99–110`, `AbstractRecruitEntity.java:1046–1082`,
  upstream d9df864d). Worksite, noble hire, village and spawn egg creation
  draw a fresh starter set and ammunition roll per unit from the host
  gameplay RNG. Patrols use their own spawn RNG and still apply their
  patrol-specific loadouts. Configured `*StartEquipments` sets use the same
  draw. Hosts without world RNG retain coordinate-based defaults, and saved
  recruits retain their original equipment and reserves.

- Injured recruits regenerate 0.02 health per loaded guard tick when hunger
  is at least 70, including before hiring (AbstractRecruitEntity.java:205–224).
  Unowned recruits also advance periodic hunger and recover morale when healthy
  or saturated (RecruitEatGoal.java:23–35; AbstractRecruitEntity.java:1513–1523).
  Ownership remains required for target acquisition and morale penalties.
- Owned recruits now lose morale when unsaturated (hunger below 90 and
  morale above 35), lose two additional points when starving (hunger at most
  1), and recover two points when below 65 morale and either saturated or at
  least 85% healthy. All conditions use the original morale for that update.
  Nobles are exempt. With `RecruitsStarving` enabled (default false), the
  loaded guard applies 0.25 native starvation damage after each hunger interval
  at exact zero hunger, including subsequent intervals spent at zero,
  before attempting to eat; lethal damage leaves the food unconsumed
  (RecruitsServerConfig.java:321–329; AbstractRecruitEntity.java:1559–1581).
  The loaded guard checks morale before hunger every
  1,200 ticks (AbstractRecruitEntity.java:1509–1532,1622–1628;
  RecruitEatGoal.java:28–35). Hunger decreases every 20 loaded ticks by
  1/60 point while holding or 2/60 otherwise, using the current order and
  preserving the fraction across saves (AbstractRecruitEntity.java:1563–1579).
  The restart-time boolean `RecruitsUpdateHungerAndMorale` defaults to true;
  false skips both periodic updates and their morale effects, but leaves
  passive regeneration, direct feeding and combat changes intact
  (RecruitsServerConfig.java:331–339; RecruitEatGoal.java:23–35).
  Positive accepted hits reduce morale by 0.25 even if armor is absent or
  bypassed (AbstractRecruitEntity.java:1364–1372, upstream d9df864d).
  Refused hits are excluded by the existing host callback, whereas the source
  reduces morale before delegating damage to vanilla. Morale changes during
  combat, feeding, manual payment and the periodic owned-unit update apply
  the source's 200-tick native weakness, slowness, nausea, strength and
  resistance bands (AbstractRecruitEntity.java:840–843,1534–1560), without
  replacing effects already present. Explicit melee damage still uses the
  port's morale multiplier; native effect application is not exact damage
  calculation parity. Recruits consume saved food when their health and
  hunger meet the eating thresholds.
- Payment follows the source's configurable loaded-time interval, configured
  currency and wage amount, independently of periodic hunger/morale updates
  (AbstractRecruitEntity.java:222–228,2305–2355). The stock interaction
  deposits plain currency as prepaid credit; elapsed time and credit survive
  reloads. Credit is denominated in wage units, not withdrawable stacks.
  Unpaid wages trigger 30% morale loss, dismissal or discard. The keep-team
  variant retains the former faction independently of ownership.
- Chest and entity upkeep (RecruitUpkeepPosGoal.java, RecruitUpkeepEntityGoal.java):
  the source accepts an inventory target within 100 blocks, visits it when
  hungry with no food or when payment is due, checks wages before equipment
  and ammunition, collects up to three food items, and applies a 3,000-tick
  cooldown after the visit. Block targets use a three-block interaction
  distance; entity targets use a squared distance of 50. Protection orders
  suppress upkeep. Native block and entity inventory extraction now journal
  the exact source slot and the receiving recruit's state together. Entity
  assignments retain the source UUID and follow its current loaded position,
  checking claim permission and range before each visit.
  Recruits dismount before the journaled transfer, including detaching an
  intermediate mount riding the assigned supply entity.
  Chest boats, container minecarts and chested donkeys and mules expose their existing
  inventory; unresolved loot, passengers and unavailable checkpoints reject.
  Assigning an upkeep target forces a visit even with food in reserve and
  clears the current combat target (CommandEvents.java:710–724). The pending
  visit survives reload and clears after transfer. Movement orders cancel a
  manual visit and restore its cooldown without deleting the assigned source
  (CommandEvents.java:183–190,302–306). Melee, ranged and strategic fire yield
  to a valid upkeep visit; recruits face their supply on arrival.
  Successful armor transfers play the vanilla material's equip sound; explicit
  equippable components can specify their own sound. Merely stocking spare
  gear or arrows does not play the equip sound.
  Owners receive a message when the destination is invalid, missing,
  contains no eligible food, or fails to supply all three requested food items.
  Chest opening is triggered once when eligible food is found, after wage and
  equipment transfers, instead of opening for empty or non-food inventories.
  An inaccessible inventory resolves any due wage attempt and ends the visit
  with a cooldown instead of monopolizing the upkeep goal.
  When the assigned block container is unavailable on arrival, the port
  searches the source's half-open eight-block cube for another loaded,
  claim-authorized supported inventory, preferring the first containing
  non-blacklisted food (RecruitUpkeepPosGoal.java:195–226). If only empty
  or non-food inventories qualify, a tick/entity-seeded choice is used.
  The port retains its existing supported container types and never forces
  an unloaded chunk for this search.
  The port uses prepaid credit before collecting the remaining wage
  balance, rather than preferring the chest like the Java code. This
  prevents charging a second time after a journaled debit and interrupted
  visit; the completed debit is already recorded in the recruit's credit.
  A temporary native viewer opens chests (both halves for double chests) for 30 ticks, using
  Pumpkin's lid, sound and trapped-chest signal lifecycle without a menu.
  Overlapping visits extend the lease; older hosts omit the presentation.
  Double chest logical slots resolve to the physical right or left half for
  the journaled debit, and both halves must pass the owner's claim check.
- Direct owner feeding now accepts native food components instead of only
  bread and cooked beef, excluding the restart-time `FoodBlackList` string
  array in `server.json` (defaults: poisonous potato, spider eye and pufferfish).
  An explicit list replaces the defaults, including an empty list.
  Healing uses saturation; hunger below
  90 increases by five times nutrition plus saturation, capped at 100.
  Hunger is stored to sixtieths and the source 2.5-point morale gain is
  preserved exactly. This is still manual feeding, not inventory-driven
  eating or synchronized item-use animation. See AbstractRecruitEntity.java:
  2292–2298, RecruitsServerConfig.java:95–96,180–186 and RecruitEatGoal.java:79–100.
- `AbstractRecruitEntity.shouldAttackOnNeutral` allows monsters; the port
  searches visible monsters in neutral mode, while passive never attacks.
  `RecruitRangedBowAttackGoal` and `RecruitMeleeAttackGoal` drop blocked
  targets instead of pursuing them. The guard also rechecks retained targets
  every ten ticks, staggered by entity ID, and clears occluded targets even
  when no attack goal is active (`AbstractRecruitEntity.java:136–142,248–258`).
  The schedule uses server ticks instead of entity age. Combat and scout
  reports use native per-tick sensing and trace actual block shapes between
  entity eye positions.
  Idle target searches run every 20 server ticks, staggered by entity ID
  (AbstractRecruitEntity.java:134–139,234–235,267–273). Recruits with a
  retained valid target rescan every 60 ticks, staggered by entity ID,
  keeping the current target if no candidate is found
  (upstream d9df864d, AbstractRecruitEntity.java:234–235,267–295).
  After retaliation and village defense checks, area scans pick randomly
  among the ten closest eligible enemies using the host's gameplay RNG
  (`AbstractRecruitEntity.searchForTargetsSync`). The scan inflates the
  recruit's bounding box by 40 blocks on each axis, including during Protect.
  Older hosts without the RNG stream pick the closest enemy. Visibility and
  the hold-post leash still filter candidates before the draw.
  Dead, removed or otherwise ineligible retained targets are cleared every
  guard tick independently of the area scan schedule
  (AbstractRecruitEntity.java:238-239, upstream d9df864d). Target acquisition
  still follows the existing staggered schedule.
- `RecruitEvents.canAttackRecruit` protects same-owner and same-group units.
  The port enforces both, including when a controlled arrow hits an entity
  other than its intended target. Ordinary unaffiliated villager cover remains
  a stricter policy than the release's team-based impact permission.
  Faction policy now applies to owned recruits and eligible survival/adventure
  players. Neutral seeks enemy factions or retaliates; Aggressive and Raid
  can also seek neutral units. Allied factions, friendly-fire settings and
  mutual treaties protect against acquisition and controlled arrow impacts.
  Ownerless natural patrols retain their monster targeting; player and owned
  recruit targeting still requires an owner for faction permission checks.
  Incoming recruit damage uses the damage-source hook, including player
  attacks. Significant allowed hits on recruits declare mutual war.
- `RecruitFollowOwnerGoal` uses squared start/stop distances 9 and 7 and
  rejects spectators. Ordinary follow eligibility is checked at ten-tick
  intervals, staggered by entity ID in two-tick slots for Pumpkin's
  alternating goal-start checks.
  This approximates the source's per-goal last-check timestamp; a newly
  eligible recruit may wait up to nine ticks for its slot
  (`RecruitFollowOwnerGoal.java:27–45`). Follow navigation retries every ten
  ticks relative to each goal start, with an immediate first path request
  (`RecruitFollowOwnerGoal.java:59–61,71–76`). Protect movement starts outside a
  ten-block radius of the owner and retries navigation at speed 1.15 until
  within that radius, with an immediate first path request and ten-tick
  retries relative to goal start (`RecruitProtectEntityGoal.java:36–41,55–63`), retaining
  the deterministic formation destination approximation. Mounted equines
  increase the protect range to twenty blocks, and explicit protect-entity
  orders resolve arbitrary loaded living target UUIDs. `RecruitWanderGoal` records its current
  origin on start, uses a 20-block land restriction and chooses new destinations every 200–249
  ticks. The port retains a separate transient wander origin and the saved
  hold/return anchor. Ground wandering samples up to ten horizontal offsets
  within the source's 10-block search range, with a one-block step allowance.
  It checks sturdy ground, dry collision-free feet and head cells, and
  the navigator's zero-malus requirement. It ranks candidates using native
  walk-target preference and tries them in order until the navigator finds a
  reachable path. Native water contact expands the search to 32 blocks
  horizontally, samples elevations up to 16 blocks away and raises the
  leash to 150 blocks. If no dry candidate is reachable, the search permits
  water-filled cells over sturdy ground; collisions, lava and unknown cells
  still fail closed. The 20-block land leash and 200–249-tick cadence remain
  intact. This is a conservative approximation to the source's LandRandomPos
  and DefaultRandomPos (`RecruitWanderGoal.java:58–60,73–89,101–110`).
  Captain sailing from follow, move, hold and protect orders uses the native Small Ships
  helm when that provider is loaded. The source's water routes and autonomous
  Mounted captains steer the closer broadside toward their eligible visible
  target and request fire from Small Ships. The ship's existing charge
  transaction checks its helm and debits ammunition from the hold. The
  commander resupply section covers reserve transfers, repair and remounting.
  The admin owner-teleport dismounts a recruit from its mount before relocation.
  If the recruit carries riders, native mounted teleport repositions its passenger tree.
  Wander starts and continues only without a living loaded combat target or
  with one strictly within squared distance 300 of the recruit
  (`RecruitWanderGoal.java:31–55`).
  Hold orders reserve the
  movement goal at the post and correct displacement at the source's squared
  distance threshold of 0.3 (`RecruitHoldPosGoal.java:26–46`). Melee target
  acquisition and pursuit stay strictly within squared distance 400 of the
  saved hold position (`RecruitMeleeAttackGoal.java:134–143`); targets crossing
  that boundary are released. Return retains its separate 1.5-block tolerance.
  Ground melee pursuit uses the source's fixed navigation multiplier of 1.05
  at every distance. The path retry draws a fresh 4–7-tick delay and
  adds the source's distance backoff
  (`AbstractRecruitEntity.java:345`; `RecruitMeleeAttackGoal.java:121–129`).
  Melee goal starts require squared distance at most 1024 for ordinary
  recruits and 25 for bowmen, crossbowmen and nomads
  (`RecruitMeleeAttackGoal.java:35–44`; `AbstractRecruitEntity.java:1097–1099`;
  `BowmanEntity.java:93–95`; `CrossBowmanEntity.java:173–175`).
  The port's separate target acquisition and retention limits still apply;
  the start range is not reapplied to an ongoing melee goal.
  Melee swings set their next attack deadline using the effective main-hand
  attack speed and the source formula round(20 / speed) + 7
  (`AttackUtil.java:19–28,43–48`). The deadline survives weapon changes
  within loaded combat. The source's swing animation/look gating remains
  an approximation.
  Melee combat (including the ranged unit's melee fallback) yields to an
  active move destination, so a nearby hostile cannot repeatedly interrupt
  the move goal. Melee becomes eligible again when the destination is cleared
  (`RecruitMeleeAttackGoal.java:44,70–74`, Recruits 1.15.2). Crossbowmen
  additionally defer combat during an active move unless the squared block
  distance to the destination is at most 15 and the target is strictly
  within 32 blocks. Near the destination, their combined fight goal continues
  ticking the move order while reloading or shooting, using freshly saved
  state after any shot. This approximates the source's LOOK-only combat goal
  and getOnPos block lookup (`RecruitRangedCrossbowAttackGoal.java:36,55,249–267`).
  Wandering crossbowmen do not pursue distant targets while shooting: the
  upstream wander branch requests navigation to the crossbowman itself at
  squared distance 3500 or greater (RecruitRangedCrossbowAttackGoal.java:
  95–99,292–295, recruits-upstream). The port stops navigation instead of
  requesting a path to its own position; follow orders and firing are unchanged.
  Bowmen use their own move-order limits: squared block distance to the
  destination at most 150 and squared target distance strictly below 320
  (`RecruitRangedBowAttackGoal.java:40,160–177`). They likewise continue the
  active move while shooting; retreat navigation is deferred until arrival.
- Equipment records encode full stack NBT, not just armor values. Sneak-use
  of gear when its matching slot is occupied supplies a backup; normal use
  still replaces equipment explicitly. The nine shared reserve slots retain
  at most eight food stacks, and deposits check the 64 KiB state budget.
  As in RecruitSimpleContainer.addItem, matching item/components fill existing
  stacks before new slots, using the native item stack limit. Eating decrements
  a single item; legacy one-item reserves retain their saved representation.
  Record v19 preserves spare gear alongside earlier trailers. Weapons and
  armor broken by mod-owned durability select a compatible spare using
  the source's vanilla weapon/armor priorities and same-item wear, and
  play the item-break sound for each broken item (AbstractRecruitEntity.java:1685–1760).
  Committed spare replacements now play the equipped item's sound when present
  (AbstractRecruitEntity.java:1763–1786), including native shield replacements.
  Equippable sound IDs may be strings or explicit sound-event compounds.
  Native shield breakage restores a compatible spare as soon as wear is reconciled.
  The same recruit record publishes both the exact replacement and reserve withdrawal.
  Saved spares are included in death and conscript-dismissal drops. This
  spare selection uses effective stack attack, armor and toughness modifiers
  where native component reads are available. Broken gear consumes the
  selected reserve stack while preserving the other inventory slots.
  Upstream upkeep calls wantsToPickUp before canEquipItem; ordinary weapons,
  shields and armor are admitted only when their slot is empty. Proactive
  upgrades of occupied slots from arbitrary inventories are not release behavior.
  The forced-crash scenario checks that an equipped item with a damage component returns intact after
  reloading and that a pre-commit crash preserves both stacks.
- Reproduction of the generic save barrier issue: on the integration base
  `14e55057`, `recruits-recruit-crash-checkpoint.txt` confirmed recruitment,
  emerald deduction and armor 6 before `save-all flush`. It immediately
  crashed on the success message; after restart the player's payment was
  saved but `/recruits status` returned zero and no recruit was found.
  The current engine dispatches `save-all flush` to
  `save_all_with_flush(true)` and waits for its result before reporting
  success. Round five's live run of `recruits-recruit-crash-checkpoint.txt`
  confirmed the recruit, payment and armor survive an immediate crash after
  the save acknowledgement. Injected crashes before and after the equipment
  transfer commit preserved the expected ownership of both stacks, including
  the returned iron chestplate's damage component. The final dismissal still
  fails: the interaction reports `Cannot dismiss safely at this location`,
  the recruit remains owned and the original villager is not restored. The
  dismissal assertions remain in the fixture; the full scenario is not passing.

### Shield and typed ammunition parity

- Bowmen with a ranged weapon back away from targets within squared distance
  150 while wandering or following a loaded owner within squared distance 100.
  They navigate ten blocks away at speed 1.1 while continuing the existing bow
  draw; the melee fallback below five blocks and hold orders are unchanged.
  This uses the source retreat vector without its Gaussian horizontal jitter
  (`RecruitRangedBowAttackGoal.java:70,109–113,128–137,180–202`;
  `BowmanEntity.java:249–258`, Recruits 1.15.2). Nomad, crossbowman and
  other movement orders retain their existing behavior.
  When a following bowman's loaded owner is farther than ten blocks, the
  combined fight goal instead requests follow navigation at speed 1.05 on
  the existing ten-tick retry cadence while still shooting
  (`RecruitRangedBowAttackGoal.java:180–188`;
  `RecruitFollowOwnerGoal.java:27–45,71–76`). The shared MOVE/LOOK goal
  approximates the independent Java goals; ordinary bow movement resumes
  when the owner is within ten blocks.

- Bowmen and nomads now wait a full 20 ticks before their first shot and
  after each distance-dependent cooldown (`RecruitRangedBowAttackGoal.java:98–105,140–156`,
  `NomadAttackAI.java:126–137`). The draw is transient and cancelled on
  goal stop, target changes, melee fallback or lost ammunition. Native
  hand-stack and item-use synchronization drives the bow draw. Crossbows
  wait through a 40-tick reload and separate aim/shoot stages
  before the first and subsequent shots (CrossbowWeapon.java:44–46;
  RecruitRangedCrossbowAttackGoal.java:102–105,173–231). The visibility counter
  accumulates during reload, so continuous sight permits shooting on the tick
  after aiming. Losing ammunition, switching targets, leaving ranged combat
  or stopping the goal cancels transient charge. The source load-completion
  sound plays when the charge becomes loaded, and the native hand mirror
  carries its charged component until firing or cancellation. Strategic fire
  uses the stock
  `strategic-fire` and `strategic-fire-off` commands, the source's distance
  bands and high-arc launch calculation, a 20-tick draw and distance-dependent
  cooldown (RecruitStrategicFire.java:33–139; BowmanEntity.java:208–244).
  The persistent block target is cancelled by new movement orders. The
  fallback holds position while firing and shares controlled projectile
  lifetime, damage authorization, ammunition and weapon wear with normal
  ranged combat; it does not reproduce the custom client aim animation.

- Shield policy follows `UseShield.java:26-96`: forced blocking ignores
  following, move orders and cooldown, but still requires a shield and no
  swing. Normal blocking requires a self-targeting threat; ranged distance
  must exceed 1.5 times squared reach, melee distance must be strictly below
  120 (70 for mounted horsemen). Native item-use start/tick/stop sets
  movement speed to 0.12/0.16/0.3. Shield-disable cooldown is 100 ticks for
  shieldmen and their horseman subclass (`RecruitShieldmanEntity.java:41-43`,
  `HorsemanEntity.java:37`), 200 otherwise (`AbstractRecruitEntity.java:610-612`).
  `AbstractRecruitEntity.java:1389,1777-1803,1850-1870` wears the offhand
  shield one point per invocation (including the pre-hurt invocation),
  replaces a broken shield from inventory, and stops use when disabled.
  The pre-hurt callback delegates wear to native stack damage only if the
  host reports actual blocking; it never cancels damage.
- Shield use runs against the persisted offhand stack. Native resolution
  checks angle, delay, bypass and projectile piercing, then applies one
  point of wear for an accepted block, in addition to the pre-hurt wear.
  The recruit's class cooldown starts only on an actual native disable.
  Threat checks read the target's live bow use time and crossbow charge.
  Forced orders use the recruit's saved command state. A broken shield draws
  one compatible stack from the saved reserve. The live spare-shield restart
  scenario confirmed that a shield at damage 335 breaks after reload and
  the saved spare is equipped with its original damage component (21).
- `BowmanEntity.java:155-163,216-224` passes the selected projectile stack
  to vanilla, inherited by nomads (`NomadEntity.java:36`).
  `CrossbowWeapon.java:58-60,136-155` explicitly constructs a plain arrow:
  the crossbow fires the plain arrow carrier. Bowmen and nomads can
  select typed reserve ammunition or an offhand arrow. Controlled shots
  carry the complete stack and firing weapon. Spectral and tipped effects
  use Pumpkin's native post-hit path after accepted hostile damage.
  Bowmen and nomads also read Power from the selected ammunition
  stack before consumption, adding 0.5 base damage per level as in
  `BowmanEntity.java:155–166`; the plain reserve and crossbow shots supply
  no ammunition Power bonus. Controlled damage uses the recruit's own
  ballistic damage calculation.
  `AbstractInventoryEntity.java:375-392` consumes the first stack
  tagged as arrows. With required ammunition, the port debits the single
  offhand arrow or a matching reserve stack, then uses its legacy plain
  reserve. Infinity applies the same consumption exception as before.
- Bowmen and nomads snapshot Flame from the selected ammunition before
  consumption (`BowmanEntity.java:155–169,211–226`; `NomadEntity.java:36`).
  A Flame shot ignites its carrier for 2,000 ticks and hostile victims for
  100 ticks before native damage; rejected damage restores the previous fire
  timer.
  Crossbows and the unenchanted reserve have no ammunition Flame. The
  controlled flight extinguishes the arrow and clears the victim ignition
  when the current block contains water or the host reports local rain.
  The live friendly-cover scenario passed on the new arrow interface:
  a friendly villager and shielded target retained their health, and the
  hostile target took damage after the cover was removed.
- The host's appended typed arrow interface uses native duration, effect
  flags, source attribution, and instant effects. The sweeping recruit arrow
  retains its lease until the hit is decided or terrain recovery embeds it.

## Authored routes (Recruits 1.15.2)

- `RecruitsRoute.java` stores named routes, ordered coordinates and optional
  WAIT actions; its client-side file store is replaced by the owner-scoped
  `authored_routes` world archive. Chat commands create, inspect, rename,
  delete, append, replace and remove waypoints, with one-based indices,
  the upstream 512-point limit and bounded names and wait seconds.
- `MessageTransferRoute` / `MessageToClientReceiveRoute`: an online player's
  route can be copied to another owner's archive without overwriting a route.
  Paged chat export/import preserves coordinates, waits and order in chunks of
  three points; each import must match the destination's next index, so a replay
  is rejected. The archive rejects malformed JSON instead of overwriting it.
  Route mutations, including each acknowledged import segment and roster edits,
  synchronously commit the save snapshot before returning success.
  The companion editor is described below. A local migration tool reads the
  upstream uncompressed NBT route files and produces indexed import commands;
  it can also write legacy NBT from exported waypoint segments. It never sends
  local file paths to the server or overwrites an existing file. See the route
  migration instructions below. Waypoint display names and source UUIDs are
  not represented in the native route archive. The pinned Java release uses
  client route files and transfer messages, with no registered route item.
- `MessagePatrolLeaderSetRoute` and `AbstractLeaderEntity` route movement:
  assigning a snapshot to a nearby owned land patrol leader selects the
  nearest horizontal point, resolves loaded surface heights, cycles points
  and retains the current index, wait and assigned route identity in version 11
  recruit state. Legacy snapshots decode without an ID; assigning an existing
  route lazily allocates a persistent ID. Renaming preserves that ID, while
  deletion/recreation and transferring a copy allocate different IDs.
  The existing MOVE patrol goal handles pathing and lets combat interrupt it.
  Waits advance on loaded one-second ticks while within squared distance five.
  Ordinary movement orders, transfers and dismissal cancel the route.
  `AbstractLeaderEntity.hurt` triggers retreat below one quarter health;
  the leader now reverses its route, drops combat targets, and persists its
  retreat flag in the unused high bit of the encoded index. At waypoint zero
  it waits for health recovery rather than immediately cycling back into
  combat. Commander-directed resupply uses the persistent army roster described
  below. Land leaders compare army strength using the contact rules described
  under Commander tactics.
  Mounted captains can follow the same authored route, turn at loaded
  water waypoints, and use the source's squared arrival thresholds.
  A bounded surface search routes the hull around land and rejects unloaded
  water. The captain looks for visible enemies within 100 blocks of the helm
  and prioritizes the nearest occupied hostile Small Ships hull over land
  targets. The companion route map also supports client-side explored terrain
  across the full coordinate range (see Patrol route map below).

## Named groups (Recruits 1.15.2)

- `RecruitsGroupsManager`, `MessageUpdateGroup`, `MessageGroup`,
  `MessageMergeGroup` and `MessageSplitGroup`: world archive stores
  owner-scoped group names, stable IDs and flattened merge redirects.
  Group creation, rename, list, individual assignment and bulk assignment
  are exposed by chat commands; existing banner groups still work.
  Group orders, static formations and horn/bell shortcuts resolve old IDs.
  Splitting alternates members in stable UUID order across the saved roster.
  The chosen UUIDs and final group survive unload, repeated splits, mergers,
  and server restart. The entity applies the change after loading, using the
  same journal decision to consume its pending orders. The ownership epoch
  prevents an old command from applying after transfer or rehire. Older
  worlds backfill membership when each recruit next loads. The companion
  editor at `/recruits groups screen` creates, renames, splits and merges
  groups through the command's roster logic. Group icons persist with the
  selected release icon index and use stock item icons in the companion.
  Regression coverage checks
  identity, ownership and redirect serialization.

## Territory claims (Recruits 1.15.2)

- `RecruitsClaimManager` and `RecruitsClaimSaveData`: the registered `claims`
  archive stores claim geometry, owner, team, flags, health and next ID.
  Commands read the current archive; corrupt saved data is not overwritten.
  Purchases compare its preimage and complete currency stacks in one durable
  player/archive transaction. Rejected transactions leave both unchanged.
- `MessageUpdateClaim` and `MessageDeleteClaim`: stock command equivalents
  use server-side position and UUID, reject overlap and non-owner edits, and
  preserve the 5x5 geometry, faction buffer and configured expansion limit.
  Create/extend/remove target the player's current chunk. Newly created
  faction territories use a distinct faction key and require the current
  faction leader to create them; current claim owners and faction leaders
  can edit and transfer ownership to online faction members. Existing
  scoreboard/personal territories preserve their original key and access.
  The maintenance tick removes disbanded faction territories; ID reuse
  is rejected until cleanup so a replacement faction cannot inherit them.
- `ClaimEvents`: the global block permission callback enforces final player
  placement/destruction, including vanilla blocks, with creative-operator
  bypass. The global explosion callback filters protected positions.
  Right-click ray interception, vanilla block tags and the native container
  interface identify interactive targets, including mod containers exposed
  through that interface. Empty buckets resolve loaded source fluids
  before the first outline hit. Bucket hits require membership independently
  of interaction flags. Creative players with operator level two bypass
  the pre-use checks, as on final player placement and breaking. See `claim_protection.rs`.
  The final placement hook also covers non-player sources.
- `ClaimEvents.java:119-356`: registered Overworld tick detects sieges every
  300 ticks and applies three health damage every 100 ticks. Counts include
  loaded hostile faction players and living units, with duplicate box hits
  removed and active treaties respected. Main attacker continuity follows
  the source anti-steal threshold rule. On conquest the winning leader gains
  the territory and health resets; below threshold the siege aborts. Admin
  claims do not start sieges. Missing chunks do not load for scanning, so
  entirely unloaded territories pause. The owner-online gate checks all
  dimensions. The siege action bar shows attacker and defender counts and
  their ratio. Detection assigns vanilla villagers and unowned nobles to
  the territory's faction. The main attacker and health survive normal
  saves. The route terrain preview tints sampled ordinary, admin, and besieged
  territories. The native villager alarm interface drives hide/meet brain
  transitions after the territory state is saved. Optional Java-addon siege
  events are not exposed to native mods.
- Regression tests cover claim geometry and costs, archive serialization and
  corrupt-data rejection, multi-stack currency debit and action permissions.
  CI must validate compilation and execution; the live restart and protection
  behavior has not been exercised in this worktree.

## Commander tactics

Use `/recruits route army-screen <recruit>` on a nearby owned commander with an
assigned roster. Engage, Hold, and Keep Patrolling persist with the roster and
apply only to the current owner and ownership epoch. Land leaders scan visible,
loaded enemies on the source's ten-second cadence and compare troop count,
average health and morale, and ranged superiority. Regroup, advance, charge,
attack, and retreat set posts for infantry, shieldmen, ranged troops, and cavalry.
The controller distributes targets across the roster and uses the existing
faction and treaty checks before applying each target. Returning to patrol drops
the contact plan. Captains retain naval targeting and use the same contact
settings to hold the helm or ignore enemies. These are implementation checks
until a gameplay scenario exercises them.

## Commander resupply

`AbstractLeaderEntity.java:229–253,340–349,386–422` and
`RecruitCommanderUtil.java:173–185` drive forced upkeep at waypoint zero.
The authored route persists its resupply phase and remaining minimum wait or
retry delay in an optional backwards-compatible trailer. The leader shares
its validated block/entity source with its explicitly assigned army roster
(including merged group aliases), stops combat and waits for loaded forced visits to
finish, with a 50-second minimum and 600-second retry delay. The source's
absolute average health and morale thresholds bypass that retry delay.
`NPCArmy.save/load` and `MessageAssignGroupToCompanion` persist recruit UUIDs.
The stock `route army-assign` command snapshots nearby members of the leader's
explicit group into the owner-scoped archive; clear and show operate on that
same roster. Missing/unloaded entities are retained, and loaded entities must
match their saved UUID, owner and current group before receiving resupply.
Reassigning a member removes it from its previous army for that owner.
Captains can command a roster and resupply with Small Ships. They stop the
helm at waypoint zero, wait for the hull to settle, dismount the captain and
loaded crew visiting the supply source, and remount them on the same hull.
Hull damage above ten or a fitted cannon ship with
fewer than 32 cannonballs can bypass the retry delay. Once back at the helm,
each one-second pass prioritizes a 10–14 point repair for one iron nugget and
one plank, then deposits exact cannonball stacks while the hold has space and
fewer than 128 rounds. These edits and the recruit's reserve debit use one
persisted root. The captain stocks cannonballs, planks and nuggets from
the selected upkeep inventory under the release's reserve thresholds.
Ranged units can stock exact tipped and spectral stacks from that source.
Loaded crew receive remount orders after provisioning. Unloaded roster members
retain a replacement movement order in the saved groups archive. On load,
the visit checks the commander, current assignment, ownership epoch and
dimension, and the host journals the order consumption and recruit state
together once a mob checkpoint is available. The commander can resume patrol
while missing members are still unloaded. Remounting deferred crew after the
ship has departed uses the persisted commander assignment: after upkeep ends,
the recruit resumes protection of the captain and the automatic boat transfer
retries on proximity to the occupied hull. This does not teleport crew to an
unloaded ship; the crew must reach the vessel. The protect-boat restart scenario
verifies the shared automatic boarding path in a vanilla boat; a full Small Ships
deferred-crew resupply voyage across restart remains unverified. Recruits and
Small Ships pass joint startup.


## This branch's gameplay checks

1. Passed: `tests/scenarios/recruits-unloaded-groups.txt` explicitly restarts
   far from the original units and verifies their chunks are not loaded before
   splitting the saved roster. It queues a formation for one group and a
   dismissal for the other, restarts again, then confirms exactly one owned
   recruit remains in the original group and none in the reserve.
2. Run `tests/client/recruits-native-screens.txt` with the Recruits package in
   the subject mods directory. It checks the worksite and faction dialog
   titles and captures the actual screens. Open an unhired recruit with an
   empty hand. Check the price and
   required nearby villager. Open a noble's offer dialog, select an in-stock
   class and buy it with the indicated currency. With a second account,
   request faction membership and approve it from the leader's faction screen.
3. Equip, replace and remove all four armor pieces. With the companion
   installed, check each slot through chunk reload and restart. Watch a
   crossbowman load, aim, shoot and cancel as the target is lost. Check that the
   held projectile graphic disappears and no extra ammunition is consumed.
4. Mount a captain on a staffed Small Ships helm with cannon ammunition in
   the hold. Assign an authored route around an island. Bring a hostile ship
   into range. Check that the captain turns a broadside, that the hold loses
   one round per charged cannon, and that no shot starts when the captain is
   dismounted or the target becomes allied.
5. Compare plain and enchanted weapon hits against ordinary and tagged
   targets. Change the archer's equipment after launch and verify that the
   impact still uses the original weapon.
### Patrol route map

Run `/recruits route screen` to create, open and delete saved routes. The
delete screen confirms against the displayed revision. `/recruits route map <name>`
opens an owned route directly. The companion plots the
ordered X/Z path on a sampled height map of loaded terrain. Click the map to
enter X/Z and append a waypoint at its loaded surface, or enter X/Y/Z and
wait seconds directly. Numbered edits replace, reorder and remove waypoints or
change their wait time. The editor also supports renaming, clipboard segments
and transfer to another player in the same world. The server accepts changes
against the opened route revision and checks ownership on every action.
The companion samples received chunks even when the map is closed and saves
terrain colors and surface heights in independently checkpointed local regions,
scoped to server address, player UUID and dimension. Scroll to zoom and
right-drag to pan across the world. Previously visited terrain remains visible
after disconnect and can supply explicit waypoint coordinates without loading
server chunks. The original texture-derived palette and exact world-map HUD
are not reproduced; this uses native block map colors and the initial server
claim overlay. Replacing a world at the same server address may require
clearing the corresponding local exploration cache.

### Legacy route files

From this repository, run `cargo run -p recruits --example route_file -- import
<path-to-route.nbt>`. Copy the generated commands into chat in order, stopping
if route creation fails (for example, a route with that name already exists).
The route name, ordered coordinates and WAIT seconds are preserved. To export
back to the Java release, save the command output from
`/recruits route export <name> 1`, then indices 4, 7, etc., in a text file and
run `cargo run -p recruits --example route_file -- export "<name>"
<segments.txt> <new-route.nbt>`. Bare copied segments also work in order.
The release assigns a UUID on load; generated waypoint names are numbered.
Malformed files, out-of-range coordinates/waits and more than 512 points are
rejected before output.

The route-file conversion tests pass in both directions.
`tests/scenarios/recruits-route-restart.txt` also passed: import three ordered
waypoints, reject a repeated segment, kill the server immediately after the
successful import, and verify all three positions and waits on restart.
