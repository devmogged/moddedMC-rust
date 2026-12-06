# Legendary Monsters 2.2.4 — host integration and runtime gate

The native mod crate owns Legendary sources, resources and dedicated
`legendary-monsters-*` runtime scenarios. Host/SDK/Pumpkin integration
remains with the prime worker. No proprietary assets are redistributed.

## Verified 2.2.4 release evidence

The original Oct 23 release JAR is 44,757,511 bytes, SHA-256:

`5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136`

The exact JAR and independently decompiled `ModItems.java` pass the pinned
release audit: **60** original item-model registrations, 23 recipes, seven
vanilla item tags, three original jukebox songs, **13** native entity loot
tables (12 matched to original source plus a deliberately empty Fractured
table, which has no original source loot), two natural biome modifiers and
spawn-predicate metadata. Fractured Apostle *does* have original drops
(0–2 Books and 0–4 Paper); previous contradictory notes were corrected.
The original JAR and extracted Java stay in ignored local cache.

## Soul Candle

The 2.2.4 NeoForge release's `ModBlocks`, `SoulCandleBlock` and
`AbstractSoulCandleBlock` bytecode define a plain block item, 16 block states,
candle material, center support for placement, and light level three per lit
candle. The port uses the released recipe, loot and candle tag. The four-candle
block drops one item. Count, waterlogging and lit status live in block state.
The release's collision and selection boxes are registered explicitly for the
server and companion. The unit test checks all 16 state selectors, physical
templates, models and bounds. `legendary-monsters-soul-candle.txt` covers
survival crafting, stacking, flint and steel, bucket extinguishing, wet
ignition refusal, loot and a graceful restart. Runtime coverage is pending.

The released class defines the legacy `use` signature while NeoForge 1.21.1
dispatches through `useItemOn` and `useWithoutItem`. It inherits its explosion
handling from `Block`. On a host that supports the candle opt-out tags, the
Soul Candle stays lit through empty-hand use and wind-charge gusts.
`legendary-monsters-soul-candle-extinguish-parity.txt` checks both cases with
vanilla candle controls and verifies that water still puts out the Soul
Candle. Runtime coverage is pending. The cyan candle models are vanilla
baselines. The companion fixture `tests/client/legendary-monsters-soul-candle.txt`
covers model resolution and selection geometry. The release's blue flame,
wick smoke placement and ambient sound remain pending client work.

## Encounter structures

The 2.2.4 catalog supplies 11 ordinary jigsaw structures, their placements,
pools, biome tags and locator tags. The original NBT templates stay local.
For the bot scenario, package with `scripts/pack-mod.ps1 -Crate
legendary-monsters -IncludeStructureTemplates -AssetPack <templates.zip>`.
Use a ZIP containing the 17 `.nbt` files named by this crate's template pools,
at their original paths under `data/legendary_monsters/structure/`.
The scenario uses seed `4267` and visits the Ruined Pyramid,
Warped Fungussus Nest and Shulker Tower before saving and restarting.

The release's Collapsed Kingdom and Space Station use a custom jigsaw type.
Their placement and the remaining encounter mob implementations are pending.

## Generic natural spawning required in host/Pumpkin

Both NeoForge modifiers are already packaged under
`data/legendary_monsters/neoforge/biome_modifier/`:

| Native mob kind | Biomes | Weight | Min–max group | Placement |
| --- | --- | ---: | ---: | --- |
| `legendary_monsters:bomber` | `minecraft:desert` | 75 | 1–4 | ON_GROUND, MOTION_BLOCKING_NO_LEAVES, vanilla Monster.checkMonsterSpawnRules |
| `legendary_monsters:chorusling` | `minecraft:end_highlands`, `minecraft:end_midlands`, `minecraft:small_end_islands` | 3 | 1 | ON_GROUND, MOTION_BLOCKING_NO_LEAVES, End Stone below, air at feet and head, Y greater than minBuildHeight + 5, vanilla Monster.checkMonsterSpawnRules |

All clauses are from **wired callback methods** in the version-pinned
`ModSpawnPlacements.class` bootstrap (`javap -v -p`). The class contains two
similarly named unused candidate methods, `canSpawnInTheDesert` and
`BomberEntity.canSpawn` (Y>100); neither is registered for a natural spawn.
Do not apply those dead methods to vanilla spawn rules. The exact compact
fixture is at `tools/fixtures/natural_spawns_2_2_4.json`.

The native SDK registers the four biome entries explicitly in `wilds.rs`; the retained source JSON is audit metadata. The host supports weighted native spawn pools. Chorusling uses world height bounds, End Stone, two air blocks and hostile darkness; Bomber retains carrier monster rules. Runtime Bomber v2 passed positive spawning, restart and plains exclusion. Chorusling v1 passed gameplay checks and restart, with only an obsolete startup log assertion failing. Structure-only Ambusher and Spiky Bug never enter these pools.

## Native capabilities implemented now

`wilds.rs`: versioned 29-byte per-mob Chorusling timing/path/retaliation state,
source player/AbstractFlameborn/snow-golem target priorities, UUID-retained
HurtBy targeting, 4–10 tick pursuit refresh, water FloatGoal and water-avoiding
idle movement. Bomber keeps Creeper's actual 30-tick fuse, ignition/lightning
and explosion behavior; native goals add its priority-1 iron-golem targeting,
Goat rejection, FloatGoal and non-damaging speed-1 melee pursuit.
Spawn eggs: thirteen original egg IDs, source Epic rarity, collision-checked
non-operator block use, survival consumption and creative preservation.
`encounters.rs`: source-typed hurt callback dispatch; Ambusher uses its source
15-tick animation, frame-eight current-target frontal hit, 3.5-block activation
radius and three-reinforcement encounter.
Both new wild mobs have source-matched entity loot and registered item IDs.
`flavor.rs`: four ordinary 2.2.4 custom tooltip items, including the native
Bomber's ancient sandstone drop, with source English lore text. Pumpkin's
current basic Lore component loses style metadata (gray/italic), so preserve
styles later through the generic host text-component API.
`equipment.rs`: adds the source's plain VOID-tier `void_sword` beside the
five Enderitium tools and upgrade template. Repairs use the original
`dinosaur_bone` through `legendary_monsters:void_sword_repair` tag.
The Knight's Sword uses the released iron sword, 250 durability, two blade
halves plus one stick recipe and sword tag. `javap -p -c` confirms that both
its +5 damage and -2.3 speed modifiers target ATTACK_DAMAGE, not attack speed.
The native item preserves these separate modifier IDs. Optional
`config/legendary-monsters/knights_sword.txt` accepts `damage_multiplier`
and `speed_multiplier` (each default 1, range 0–1000); read at registration.
Default runtime scenario v2 crafted the sword, consumed all ingredients and
verified 3.7 attack damage / 4 attack speed before and after restart with
hotbar reselection. Initial login modifier restoration is a host gap (#610),
not an item persistence failure.
Configured runtime scenario v1 (damage multiplier 2, speed multiplier 0.5)
passed the same checks at 9.85 damage / 4 speed. Both used shared server
`3c624f9697de` and package SHA-256
`D3032301AE88B4371029C1176B734766FECB9432B172C467307E02F481E397A0`.
The Somber Key uses the released `GOLDEN_HALBERD` tier (the older public
Java source names `GOLD` instead). Its explicit durability is 350, rarity
Epic, enchantability 15, repair ingredient Gold Block, and its shapeless
recipe consumes one key ring and one key blade. Both mainhand modifiers
target attack damage: +6.5 and -2.5, with separate source modifier IDs.
`config/legendary-monsters/somber_key.txt` accepts the same independent
0–1000 damage and speed multipliers as the Knight's Sword. The Somber
Trapdoor's lock interaction is a separate remaining mechanic.
Both Somber Key scenarios passed on shared server `708ecbb610b4`, seed
20261126, with debug package SHA-256
`FFDCBAE94B502AE4BEFDE5382F0E47CFA149AC385126A64E05AEF169D8D635E2`.
The fresh/restart scenario (`run/w9-legendary-somber-key-v3/scenario.log`)
checks crafting, the 5 damage / 4 speed attributes, anvil rejection of Gold
Ingot and acceptance of one Gold Block (100 to 13 damage), retained item
identity and wear, survival at damage 349, and breakage at 350. The configured
scenario (`run/w9-legendary-somber-key-config-v1/scenario.log`) checks 12.75
damage / 4 speed before and after restart and the unaffected Knight's Sword.
The first run incorrectly inspected immutable defaults in saved stack NBT;
the second had a duplicate ravager target. Both fixture errors were corrected.
Epic rarity and original model/tooltip presentation still need a graphical
client; the component test checks the encoded defaults.
The Anchor Handle uses the release's iron sword tier and separate +5/-3
mainhand attack-damage modifiers, with `anchor_handle.txt` accepting independent
damage and speed multipliers. The original 600-tick smelting recipe produces
one Molten Metal Ingot and specifies one experience. Fresh/restart scenario
`run/w9-legendary-anchor-handle-v2/scenario.log` verified default 3 damage,
4 speed, iron ingot repair from 100 to 38 wear, smelting, persisted output
and held stack, and breakage at 250 wear. The configured scenario
`run/w9-legendary-anchor-handle-config-v1/scenario.log` verified 9.5 damage,
4 speed and independent Knight's Sword attributes across restart. Both passed
on server `708ecbb610b4`, package SHA-256
`9C35BA245089184B1A2F3ACDF286DD6E79A13922CD1D7C695084959C7BD1DFBA`.
The first wear fixture spawned a hostile mob in peaceful difficulty; v2
corrected that setup. Original model, exact furnace XP collection and
NeoForge primary-enchantment override remain to be checked.

The Somber Trapdoor now registers all 96 released property combinations
(four facings, two parts, occupied/open flags, and lock values 0–2). Successful
player placement writes the eight surrounding parts with the clockwise facing.
Only the closed center accepts a Somber Key, consuming one in survival and
none in creative; the nine cells stay solid for 22 game ticks and become
non-colliding with `locks_unlocked=2` on tick 23. The source proximity text
and chain sound are sent; creative center destruction clears the other cells
when the facing-adjacent UP part exists. No source loot table exists.
`run/w9-legendary-somber-trapdoor-v3/scenario.log` and
`run/w9-legendary-somber-resume-v1/scenario.log` passed on server
`708ecbb610b4`, package SHA-256
`B7E3948F7ED61A91A714C854C2D46610C171776451EFB6C6488C5AF1A63224A0`.
They prove nine-cell placement, wrong item/side rejection, 22/23-tick
boundary, survival debit, creative retention, solid/open collision (armor
stand Y=106/105), completed and interrupted opening across graceful restart,
and creative removal. The first run counted network callbacks during freeze
and attempted creative destruction with a sword; game-time gating and an
empty hand corrected those failures. Persisted pending animation resumes
after restart instead of depending on the release's volatile animation flag.
The original animated model, lightning/ring particles, styled localized
action bar, tooltip and exact open outline remain graphical/client gaps;
the open structure-void carrier has empty collision. Multi-cell writes and
key consumption are not a crash-atomic transaction. Original assets stay
outside git.
`chorus_blade.rs`: source Chorus Blade 10-candidate short-range teleport,
60-tick cooldown, Enderman sound and VOID-tier sword. It uses generic
`InteractionExtension::ImmediateItemUse`, `EntitiesExtension::Player` and
`Player::teleport`, which dispatches the player's real host-side teleport
instead of mutating only the server entity position. Stock-client movement
packets and block-collision conditions still need the live scenario gate.
`warper.rs`: Rare Entity Warper mainhand ability. Right-click moves every
eligible nearby entity (source's 4-block-expanded AABB, excludes dropped
items and armor stands), nearest-first, to the player's location. It emits
10 End Rod particles and an Enderman sound **per target** and triggers a
140-tick cooldown only when targets exist. Uses `Player::teleport` for actual
players. The original's offhand wear cannot be implemented without a used
hand identifier and durable stack damage in generic `UseItem`.
`discs.rs`: three 2.2.4 Epic nonstacking records with original song durations,
translation keys and comparator signal 15; only rights-cleared original
assets can supply the recorded audio. `wilds.rs` now emits the source
`chorusling_attack` cue on swing animation boundaries to stock clients.
`wandering_eye.rs`: additional native Space Station species with sourced
30-health/armor/knockback/AI stats; original player/golem targeting and
Annihilation Team exclusion; 55-tick persistent attack state, dash frame19,
12-damage 180-degree sweep frame22, fall/suffocation immunity, and >10-block
fall escape teleport. Wandering Eye and both Flameborn species now read native fall distance through the Effects SDK, retrying escape while above the source threshold. Legacy serialized fall accumulators remain readable but are no longer authoritative. No biome modifiers add this
structure-only enemy to natural spawns. Original eye loot, tag and spawn egg
are packaged.
`annihilation_bottle.rs`: source Rare stack-64 bottle item on a stock
splash-potion carrier; it remains throwable by unmodified clients. Source
custom projectile ignition/damage requires a generic thrown-potion impact
extension, as does exact gravity and death-animation parity.
The released bottle recipe consumes an eye of ender and glass bottle for eight
bottles. Four Enderitium ingots, four end stone and one bottle craft the
Uncommon, stack-64 Annihilator upgrade template, including source English lore.
The fresh/restart `legendary-monsters-annihilator-template` v1 scenario passed
with one template, seven remaining bottles and no remaining ingots/end stone
on shared server `3c624f9697de`, package SHA-256
`74EE1164A7CE8A2AEC65DC0AE10CC61AF2AE48A1B71C13769D58E215F06CEB17`.
All four Annihilator armor pieces and their released Netherite + Portal Shard
smithing recipes are registered. The material has defense 6/12/8/5 by slot,
4 toughness and 0.2 knockback resistance per piece, enchantability 35,
Enderitium repair, Epic rarity and fire resistance. The release resets damage
to zero; the native unbreakable component prevents wear. The fresh/restart
`legendary-monsters-annihilator-armor` v1 scenario on shared server
`59a1a266d0fb`, package SHA-256
`751908ED9DE9DF4DC3E9253C60B0996A85E53A62D926DB03837D5701E17DD8ED`,
verified four upgrades with exact input consumption, separately equipped
pieces and persisted identities, 30 (vanilla-capped) armor, 16 toughness and
0.8 knockback resistance.
The boots remove weakness before slowness on each worn-item tick, as in the
release. The fresh/restart `legendary-monsters-annihilator-boots` v1 scenario
on shared server `9ed3306abfcb`, package SHA-256
`6CF2D003552DE2EC242B93B21FC7CD50BA94624B44FA2798B4CD77FF80790DF8`,
verified that carrying the boots does not remove either effect, wearing them
restores attack damage and movement speed, unrelated night vision remains,
and the ability persists across restart and stops when the boots are removed.
The other three special abilities, exact wearable geometry, tooltip styles
and projectile behavior remain open.

`indestructible_block` copies Netherite's finite hardness 50 and blast
resistance 1200, with Stone sound and an explicit BLOCK piston reaction.
The original release has no mining tags, recipe or loot table for this
block; the native empty loot table avoids carrier drops. The v1 scenario
on `cc03fe596d06` (package DCDEDEFC5081965C1BABFAB7F63FD96AF0C63EF89BA0CE909616E951B89867BB,
PIDs 3064 and 32116, `run/w9-legendary-indestructible-v1/scenario.log`)
passed placement and blast checks but failed four piston/persistence
assertions: bedrock has a Normal reaction and relies on hardness -1.
After #351 landed, reinforced deepslate supplies an explicit BLOCK
reaction and opaque cube, without the wrong pickaxe tags. The revised
v2 package SHA-256
`C3198D745ABB8FC39CB0468442839EEA89813B0C9FD50412B779FBA155A108E3`
passed every fresh/restart check on the same server (PIDs 22344 and
15152), including survival placement, no pickaxe/diamond tags or loot,
ordinary stone push/pull controls, blocked push/pull, re-power after
restart and TNT resistance. Exact mining duration and presentation
remain real-client checks.
Warped Fungussus: native 100-health fire-immune Wither Skeleton carrier,
source player/golem target priority; inherited 20-tick melee and scripted
15/30-tick seven-damage hit at literal 18-block distance; 50% post-hit
short-range teleport, saved independent attack timers, native egg and
the original single Warped Mushroom Cap Part drop. Source potion/cloud
immunity, 40-tick shield cooldown, long-lived glowing drops and 60-tick
death animation await generic host extensions.

Fractured: native fire-immune 40-health species, source 35-tick frontal
sweep at frame11 with frame5 dash and 15 default-config damage, saved
animation timer, fall/suffocation immunity and original Possessed Armor
Team tag. The absent original loot file is represented by an empty
native table, preventing carrier coal/bones. Buff cancellation,
30-tick shield disable, ghostly soul particles and death animation
still require generic host/client support.

Flameborn Warrior: source fire-immune 50HP/4armor Space Station enemy with
four attack variants. Source 49-tick single combo uses dash13/hit16;
62-tick double adds dash31/hit34. Both deal 12 frontal damage; source
probabilistic attack-type selection and per-mob saved frames. Target
retaliation/player/golem/Chorusling with original Annihilation Team immunity.
Fall and suffocation immunity inherited from AbstractFlameborn, with
bounded fall teleport. Source 1–2 Enderitium Gems and original spawn egg
registered. Typed projectile dodge and original graphical animation still
need host/asset extensions.

Fractured Apostle: 50HP, armor10, resistance0.7, stock fire-immune
Wither Skeleton carrier, original Possessed Armor Team, 38-tick melee
animation (dash frame10, 14-damage frontal sweep frame13), 40-tick
Phantom Dagger summoning animation (telegraph frame8, release frame18),
source 40%-chance goals and versioned attack state. The previously saved
transient entity ID is discarded on reload with a backward-compatible v2
combat codec; attacks retain their frame and mode. Exact non-Epic spawn egg
and original **0–2 Books + 0–4 Paper** entity loot table (verified against
the release JAR). The original
dagger's seeking movement, four-damage impact and 50-tick lifetime need
a generic projectile-body/hit hook; do not replace this with
instantaneous unavoidable target damage.

Dune Sentinel: additional original Ruined Pyramid encounter with 170 health,
100 knockback and explosion-knockback resistance, 16 armor, zero movement,
30 follow range and 16 normal-difficulty attack. The native stationary
Iron Golem carrier has its original player-first/golem targeting and
retaliation, source 3.5-block melee (nine-tick initial windup and 18-tick
repeat), exact 4-by-3-block area attack, five-block knockback and per-mob
versioned melee/shoot cooldown persistence. Source immunity rejects fire,
arrows, fall, explosions, mob projectiles and tridents. The original
`dune_sentinel_spawn_egg`, `/legendary dune spawn/find`, and one
`crystal_of_sandstorm` death loot are registered. **Only melee gameplay is
currently playable**: the source also fires owned `BombEntity` projectiles
every 17 ticks within 30 blocks and summons five delayed Evoker Fangs rings
at radii 2.5 through 6.5 after a slam. Those require generic projectile
collision/owner and delayed hazard spawning from the shared host. No
instant-target damage substitute is permitted.

Haunted Guard: eleventh native species in Collapsed Kingdom; 50 health,
armor10, resistance0.7, 18 follow range, native target/retaliation/wander/
watch goals and source damage immunities (arrow, fall, trident). Its
53-tick straight attack saves the target's actual position frame13, dashes
at frame17 and applies 14-damage corridor strike frame20. Its 90-tick combo
dashes at 21/49 and has two 14-damage frontal sweeps at frames 24/52. The
saved 37-byte `LMHG` v3 per-mob record stores mode, frame, original armor
variant, cooldown, validated **f64** target snapshot and wake-state/frame,
never an entity ID. The decoder restores previous v1 f32 and v2 f64 saves.
The optional `StructureMobs::on_load` callback recognizes the source
`texture` integer (0–2) and saves the original `is_Sleep` flag in entity
mod data, preserving it through restart. The release's `IStateGoal` state 4
stops movement. The independently decompiled priority-zero `IAttackGoal`
proves the real wake trigger: an attackable living target strictly within
10 blocks, state 4 -> 5, a 15-tick awakening animation while looking at the
target, then state 0. Both wake state and remaining ticks are durably saved
by the native per-mob codec. Original 3D animation artwork still requires a
rights-cleared client asset pack; no proprietary assets are included.
Original native egg and one Long Stick Half death loot are registered;
the Java death handler's unusual random-loop extra Iron/Gold/Diamond
rewards are implemented as separately spawned items after native death.
The source randomized 3-way armor appearance cannot be shown without
licensed client assets; structure NBT sleep/wake pose, shield disable,
60-tick death animation and glowing item lifecycle still need support.

Haunted Knight: source slash/spin/parry/counter timing, typed hurt dispatch,
source body-facing sweep and collateral limits, native movement and ten-byte
LMHK v2 persistent combat/variant/repath state. The shared structure callback dispatches
Guard and Knight by native kind, falling back to original NBT ID. Exact original
sword blade loot and egg are registered. Requires native custom stun registration
and semantics (15 ticks, amplifier 0 on a successful counter hit), doMobLoot
query for variant bonus, source camera shake and rights-cleared model assets.
The dedicated `legendary-monsters-haunted-knight.txt` runtime probe is unrun.
Guard and Knight now share the source target-selector priority order (Player 1,
HurtBy 2, Iron Golem 2, Snow Golem 4) and retain the active target when a new
target has equal priority. Their area sweeps include every living non-ally,
including creative/spectator players, as the original `isEnemy` filter does.

Flameborn Guard: thirteenth native species from the Space Station. Its Wither
Skeleton carrier has source 60 health, armor8, knockback resistance1, follow
range20, speed0.1 and attack knockback0.5; the source entity is fire-immune and
1x3 blocks, and its native spawn egg uses the original item ID. Player, Iron
Golem, Snow Golem and Chorusling targeting follows source priority, with
HurtBy retaliation against any living non-ally. The 40-tick single sweep dashes
at13 and hits at16; the 60-tick double sweep dashes at15/28 and hits at18/31.
Each 180-degree sweep reaches3.25 blocks and deals12 damage. After taking a
scaled hit above one damage while idle and off cooldown, it enters its 26-tick
block state, rejects damage for the first15 ticks, teleports four blocks behind
its current target at tick11, then starts a 60-tick block cooldown. Projectile
damage triggers up to ten collision-checked teleports; fall damage is rejected,
and falls beyond ten blocks trigger the source-style
15-attempt escape teleport. Since the host exposes motion rather than exact
vanilla `fallDistance`, the saved fall accumulator sums downward velocity as a
bounded approximation. The 19-byte `LMFG` record persists attack mode and
frame, next sweep, block/attack cooldowns, fall accumulator and retaliation
timestamp without persisting entity IDs. Its exact one-roll 1–7 Enderitium Gem
loot table is registered. The two dedicated Flameborn Guard scenarios cover
egg use, attack damage, block teleport, cooldown persistence and loot; runtime
execution remains pending.

## Open host / stock-client parity gaps

- Register the custom status effects `legendary_monsters:chorus_infection`
  and `legendary_monsters:curse_of_desert` with source duration/stack behavior.
  Chorusling applies level zero for 60 ticks after an unblocked attack; Infected
  Chorus Fruit applies 160 ticks. Bomber applies level 2 for 160 ticks to
  unblocked living entities in `[x-4,y,z-4]`–`[x+4,y+3,z+4]` before exploding.
  The effect registry must preserve those exact IDs, durations, amplifiers and
  stacking rules.
- Expose `LivingEntity::is_blocking` plus a safe `Player::disable_shield(40)`
  operation that identifies the active shield item, applies its item cooldown,
  and stops item use. Chorusling currently uses the damage result as a player
  blocking proxy; this cannot distinguish a blocked hit from other rejected
  damage. Bomber's curse and Haunted Knight's area sweep also need the explicit
  blocking predicate.
- Add per-mob health/damage multiplier config. Flameborn Guard scales ordinary
  incoming damage by 0.75 through the existing generic modifier and uses the
  `FlamebornGuardDamageMutliplier` and `FlamebornGuardHealthMultiplier`
  settings in the release, which are not yet configurable here. Add
  `Player::disable_shield(30)` for its source sweep and preserve the source
  spawn-egg tint pair (0x161616/4354919).
- Expose `World::difficulty() -> Difficulty`. Chorusling's player-only
  `attackTargets` deals 8 on Easy and 5 on Normal/Hard; the current native
  request is always 5.
- Add a namespaced per-mod numeric config registry for the source
  `ChoruslingDamageMultiplier` and `HauntedKnightDamageMutliplier` (both default
  to 1.0), plus their health multipliers (also 1.0). The current native values
  match the pinned defaults; server-configured multipliers are not yet read.
- Expose `Entities::has_line_of_sight(observer, target)` for the original
  `NearestAttackableTargetGoal` checks used by Chorusling, Haunted Knight,
  Flameborn Guard and Bomber's iron-golem selector. Bomber's native Creeper
  swell goal already performs the original live line-of-sight check.
- Expose `MobAi::do_hurt_target(world, mob, target)` or a matching `Entity`
  knockback operation with target knockback-resistance handling. Chorusling's
  non-player melee calls vanilla `doHurtTarget`: 5 base damage, 0.5 attack
  knockback, target knockback and 0.6 horizontal self-motion damping. Player
  damage uses the separate difficulty-scaled `attackTargets` path.
- Chorusling's released `ChoruslingAttackGoal.checkAndPerformAttack` calls
  `super.checkAndPerformAttack` before its custom 9/18-tick attack. That
  superclass contributes a second, ordinary `MeleeAttackGoal` strike: its
  cooldown starts at zero, attacks immediately on the first in-range tick,
  then repeats every 20 ticks, gated by vanilla melee reach and line of sight.
  The current native port implements the custom 3.5-block attack animation and
  cadence; this additional superclass strike remains blocked on the LOS and
  `do_hurt_target` APIs above. It also calls `doHurtTarget` for player targets,
  separately from the difficulty-scaled custom `attackTargets` damage.
- Expose a fall callback with actual `fall_distance`, plus a way to update
  Creeper swell direction/progress and maximum fall distance (`setSwellDir`,
  `getSwell`, `setSwell`, `maxSwell`). Bomber's source
  `causeFallDamage` adds `int(fallDistance * 1.5)` to swell and caps it at
  `maxSwell - 5`; `getMaxFallDistance` is 3 without a target, otherwise
  `3 + int(health - 1)`. The current Creeper carrier does not expose these
  private values.
- Expose a one-shot `MobAi::on_pre_explosion` callback with the live entity and
  world, invoked before the carrier explosion/discard. It must run once per
  detonation so Bomber can apply the source curse. Also expose camera-shake
  delivery to nearby clients and the original cannon sound.
- Add per-goal removal/replacement for a carrier mob. Bomber replaces the
  Creeper's AvoidEntityGoal with its own MeleeAttackGoal while retaining the
  native Float, Swell, WaterAvoidingStroll and look goals; `replace_goals`
  currently clears every carrier goal at once.
- Expose per-mob collision dimensions and a navigation adapter/path type. The
  stock Wither Skeleton carriers do not match the original Flameborn Guard,
  Chorusling,
  Haunted Guard or Haunted Knight hitboxes, and their `ModPathNavigation`
  currently falls back to the host's ordinary `walk_to` navigator. The source
  path type, step height and collision dimensions affect both target reach and
  the area-sweep AABBs.
- Expose `MobAi::can_path_to(mob, target)` or a `create_path`/cached-path
  operation. Vanilla `MeleeAttackGoal.canUse` first creates and caches a path
  (or starts in immediate melee reach); the current custom Bomber, Chorusling
  and Flameborn Guard goals start whenever a valid target exists, even if no
  route can be created.
- Expose `MobAi::jump_control_jump(mob)` or a matching native JumpControl call.
  The source FloatGoal requests a jump with 80% probability on every in-water
  tick; the current mod uses a deterministic 0.42 vertical impulse as a
  temporary approximation, which cannot reproduce native ground/water jump
  semantics exactly.
- Add a delayed mob-death lifecycle hook: Chorusling, Haunted Knight and
  Flameborn Guard keep their entity for 60 death ticks and disable AI after the
  first tick. Chorusling and Haunted Knight award 2 XP; Flameborn Guard awards
  5. Dropped items use glowing item entities. The current death callback cannot
  defer removal or set XP/item-entity properties.
- Host-side mob physics must reconcile original hit boxes (Bomber 0.5 × 1.0,
  Flameborn Guard 1.0 × 3.0, Chorusling 1.0 × 2.5, Ambusher 1.5 × 1.5) with
  their stock-client carriers.
- Support source thrown bottle hit callbacks: `ThrownAnnihilationBottle` has
  0.03 gravity, speed0.5, 1 damage and 100 ticks of target fire on collision.
  Generic carrier splash-potion visuals preserve the right-click throw, but
  do not yet apply the special impact. Expose actual entity fallDistance to
  implement Flameborn Guard's and Wandering Eye's exact >10-block rescue and
  delayed deaths.
- Custom sounds/models/particles require an explicitly distributed, rights-
  cleared client asset pack. Vanilla carrier visuals remain functional without
  it. Chorusling and Flameborn Guard source-specific death animations and
  sounds differ from the vanilla Wither Skeleton until the generic host
  supports those hooks.

## Exclusive gate and reproducible checks

Source-only checks performed without taking the exclusive Cargo build gate:

```powershell
rustfmt --edition 2024 --check mods/legendary-monsters/src/wilds.rs mods/legendary-monsters/src/haunted_guard.rs mods/legendary-monsters/src/haunted_knight.rs mods/legendary-monsters/src/encounters.rs mods/legendary-monsters/src/lib.rs mods/legendary-monsters/src/eggs.rs
py -3 mods/legendary-monsters/tools/audit_artifact.py --jar cache/legendary-monsters-worker19-2.2.4.jar --decompiled D:/mc-ref/legendary-monsters-2.2.4-decompiled/net/miauczel/legendary_monsters/item/ModItems.java
py -3 mods/legendary-monsters/tools/validate_native_registry.py
```

When the prime assigns the exclusive package/runtime gate, first pack the
current mod against the freshly built ABI-compatible host:

```powershell
powershell -NoProfile -File scripts/pack-mod.ps1 -Crate legendary-monsters
```

Run the following independently with separate `-RunDir` and `-Port`, preserving
all failure logs and reproducing failures before patches:

1. `tests/scenarios/legendary-monsters-spawn-eggs.txt` — non-operator use,
   blocked placement/stack count, all thirteen persistent creature identities.
2. `tests/scenarios/legendary-monsters-chorusling.txt` — combat, immunities,
   per-mob saved recovery, restart and one-to-three fruit loot.
3. `tests/scenarios/legendary-monsters-bomber.txt` — real Creeper explosion,
   restart persistence, one Ancient Sandstone Shard and one-to-four gunpowder.
4. `tests/scenarios/legendary-monsters-chorusling-target-switch.txt` — live
   two-player aggro priority and creative-mode target switch.
   `tests/scenarios/legendary-monsters-chorusling-retaliation.txt` — a provoked
   non-golem attacker is targeted while an identical passive bystander remains
   unharmed, including across restart.
5. `tests/scenarios/legendary-monsters-wild-multiplayer.txt` — two isolated
   encounters in separate loaded chunks survive restart independently.
6. `tests/scenarios/legendary-monsters-ambusher-multiplayer.txt` — selected
   golem hit while a frontal bystander is spared, then retargeted on the first
   golem's death; saved attack state, three bugs after death and shard loot.
7. `tests/scenarios/legendary-monsters-infected-fruit.txt` — food consumption,
   source nutritional gain, no vanilla teleport, restart inventory.
8. `tests/scenarios/legendary-monsters-bomber-powered.txt` — charged lightning,
   original Creeper NBT across restart, powered mob blast without false
   vanilla-spider or creeper identity.
9. `tests/scenarios/legendary-monsters-discs.txt` — three source records,
   stock jukebox insert/eject, comparator strength, restart persistence.
10. `tests/scenarios/legendary-monsters-natural-chorusling.txt` — natural
    weighted End-biome spawn, source End Stone floor, no artificial summon,
    persisted native identity after restart and wrong-floor negative control.
11. `tests/scenarios/legendary-monsters-natural-bomber.txt` — weighted
    75-weight desert spawn, native identity despite Creeper carrier, restart,
    and plains-biome negative control.
12. `tests/scenarios/legendary-monsters-chorus-blade.txt` — source random
    right-click teleport, 60-tick cooldown, failed-landing safety, reconnect
    and held-item identity under a stock Java protocol client.
13. `tests/scenarios/legendary-monsters-entity-warper.txt` — mainhand pull of
    multiple living entities, exclusion of item and armor stand, cooldown,
    stock two-client player teleport, item and world restart persistence.
14. `tests/scenarios/legendary-monsters-wandering-eye.txt` — two-client native
    fire-immune eye, source 55-tick melee, frontal two-golem vs rear snow-golem
    damage and original 1–3 rare-bottle loot after restart.
15. `tests/scenarios/legendary-monsters-wandering-eye-survival.txt` — survival
    player target, restart in a 55-tick animation and single 12-damage swing.
16. Warped Fungussus survival scenario: both melee timers, elemental
    immunities, persistence and exact loot after restart.
17. Warped Fungussus egg scenario: stock survival block-use, stack
    consumption and native species persistence after server restart.
18. Fractured survival/restart scenario: attack timing, fall/in-wall
    immunity, saved 40-health identity and empty original loot.
19. Fractured egg scenario: survival right-click, correct native species
    and exactly one egg consumed across a restart.
20. Flameborn Warrior survival/loot scenario: ranged projectile immunity,
    randomized single/double 12-damage combo, original 1–2 Enderitium Gems
    and native identity across a full world restart.
21. Flameborn Warrior spawn-egg scenario: unmodified client block use,
    stack consumption and native 50HP identity preserved after restart.
22. Fractured Apostle survival/restart scenario: original melee and
spell windups, fall/in-wall immunity, original 0–2 book and 0–4 paper
loot without carrier bone/coal/skull, and saved 50-health native identity.
23. Fractured Apostle egg scenario: stock survival placement, one egg
consumed and native kind persisted across full restart.
24. `tests/scenarios/legendary-monsters-dune-sentinel.txt`: source 170-health
stationary cannon, 4-by-3 slam, typed immunities, native saved combat frame,
restart and exact one-crystal death loot.
25. `tests/scenarios/legendary-monsters-dune-sentinel-egg.txt`: stock-client
survival spawn egg, rejection of a blocked four-high column without charge,
then exactly one egg consumed, persistent native Dune identity across restart.
26. `tests/scenarios/legendary-monsters-haunted-guard.txt`: source 50-health
straight/combo attacks and immunities, saved variant/attack record across
restart, original Long Stick Half loot and no carrier bones.
27. `tests/scenarios/legendary-monsters-haunted-guard-egg.txt`: survival
egg, blocked three-high placement without consumption, then one egg consumed,
native 50-health mob and saved state across restart.
28. `tests/scenarios/legendary-monsters-haunted-guard-multiplayer.txt`: two
clients, two independently animated and saved guards, one killed without
affecting the other across full world restart.
29. `tests/scenarios/legendary-monsters-haunted-knight.txt`: source slash/spin,
    parry/counter timing, persistent variant, sword-blade loot and no carrier drops.
30. `tests/scenarios/legendary-monsters-haunted-knight-multiplayer.txt`: two
    independently saved Knights across restart, with isolated death.
31. `tests/scenarios/legendary-monsters-bomber-multiplayer.txt`: Goat
    retaliation rejection and independent Bomber/Iron Golem encounter behavior.
32. `tests/scenarios/legendary-monsters-chorusling-float.txt`: source water
    FloatGoal produces upward motion in the stock carrier.
33. `tests/scenarios/legendary-monsters-chorusling-retaliation-restart.txt`:
    UUID-retained non-golem retaliation after restart with an untouched bystander.
34. `tests/scenarios/legendary-monsters-flameborn-guard.txt`: source sweep timing,
    projectile/fall immunity, tick-11 behind-target block teleport, persisted
    block cooldown and exact 1–7 Enderitium Gem drop.
35. `tests/scenarios/legendary-monsters-flameborn-guard-egg.txt`: original
    spawn-egg ID, blocked three-block column, survival consumption, creative
    preservation and persistent native identity.

Use the repository's existing `scripts/scenario.ps1` command format:
`powershell -NoProfile -File scripts/scenario.ps1 -Scenario <scenario> -RunDir <fresh-distinct-dir> -Port <free-port> -Fresh`.
W9's December 1 runtime checkpoint: the full workspace `scripts/check.ps1`
gate printed `check: passed` on `1a03a499`. The subsequent debug package
(569372 bytes, SHA-256
`C2B9533781C16775C2FE91BF8E041886A3D91DA50259071540C4FDAF41C43C63`)
was exercised with shared server `10ad761367ca`, seed 20261126, port 25720.
`run/w9-legendary-discs-freshpack-v4/scenario.log` confirms survival consumption,
all three exact record IDs, comparator output 15, and restart/ejection.
`run/w9-legendary-guard-scaling-v4/scenario.log` confirms fall/projectile immunity,
12-damage sweep, block teleport, restart state, original loot and the exact
60-to-54 HP result for an 8-damage magic hit. Both scenarios exited 0.
The release artifact audit and native-registry check also passed. The earlier
disc failures used a stale archive whose sound event was a string instead of
the required inline holder; rebuilding and checking the archive resolved it.
The first rebuilt run exposed a startup-order-only assertion, removed in
favor of the exact per-record insertion checks. These results establish the
covered server interactions, not graphical-client or full-release parity.
The two natural-spawn samples are stochastic (40–120 second windows); an
isolated empty sample requires a second run and world evidence before
declaring a source-rule failure. The optional `find x y z radius` command
supports a bounded 1–128-block native-kind search for the two wild species.
First run the original `legendary-monsters-ambusher.txt` and
`legendary-monsters-spiky-bug.txt` on the same new binary as regressions.

Missing custom effects and generator spawn changes are explicit gates; passing
an operator-spawn scenario cannot establish full NeoForge parity. Test natural
spawning with true biome/height/light/group distributions after the host
`add_spawns` implementation, including darkness, mob cap and restart behavior.
