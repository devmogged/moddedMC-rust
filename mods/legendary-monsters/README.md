# Legendary Monsters — Rust port

Original target: **Legendary Monsters 2.2.4** for **Minecraft 1.21.1 NeoForge**,
published October 23, 2026. Server target: moddedMC-rust / Pumpkin's Minecraft Java 26.3.
The version gap requires explicit behavior tests against the Java original.

## Implemented: passive materials, equipment and native encounters (partial)

Exactly **27** source material/item registrations preserve the source's plain
item semantics or simple `fireResistant()` constructor, including the
`LavaEatersSkinItem` and `MoltenMetalIngotItem` subclasses and vanilla
`WritableBookItem` Guide Book. The two bones, Warped Mushroom Cap Part, Air
Rune, Withered Horn and Lava Eater's Skin use a fire-resistant carrier. Two
additional passive items, Portal Shard and Eye Crystal, use item defaults to
preserve epic rarity. Every content item retains the original
`legendary_monsters:` namespace even though the drop-in package ID is
`legendary-monsters`.

These entries need no additional Rust action callback. Their original models
and textures are **not** embedded; they must come from the owner's original
JAR. The current source inventory checks **60** original item model paths,
including native encounter drops, spawn eggs, equipment and three jukebox
records, against the exact pinned release artifact.

### Decorative full cubes and pillars

The native block catalog now includes 19 block IDs (29 states): six previous
materials and thirteen additional decorative blocks. The latter comprise the
ancient dripstone brick pillar, both cloud blocks, four full-cube Enderstone
variants, Annihilation Lantern, and five axis-bearing blocks. The released
`ModBlocks` bytecode registers even plain Enderstone and Chiseled Diorite as
`RotatedPillarBlock`; their model is axis-independent, but all three placement
axes are retained. The ancient dripstone brick pillar is a plain `Block`, not
a rotated pillar. The cloud blocks copy glass behavior with wool sound; the
lantern copies sea-lantern behavior with stone sound. Exact strength, mining
tags and source loot are staged. Empty tables prevent the engine's implicit
self-drop for the three IDs lacking source loot tables. The legacy Enderstone
Silk Touch predicate is translated to the 26.3 component predicate, retaining
the source's ordinary cobbled drop and enchanted self-drop.

The port includes 41 source recipes, of which 18 are new decorative recipes.
The source's unusual self-smelting cobbled Enderstone recipe is preserved,
not silently changed. Slabs, stairs, walls and custom behavior blocks remain
separate slices; graphical rendering, lighting and sound need real-client
comparison with the original asset pack.

`legendary-monsters-decorative.txt` passed on shared server `50297f496df8`
with debug MMC SHA-256
`E29228DA60C5132570D68DCB7AA4B2836849945875DA1CDC433C12D2383177F7` (583735 bytes),
seed 20261126, port 25720 (`run/w9-legendary-decorative-v2/scenario.log`).
The protocol bot placed all thirteen IDs in survival (all three axes of every
pillar), consumed the precise item quantities, crafted four bricks from four
Enderstone, smelted Smooth Enderstone, unlocked a stonecutting recipe, confirmed
ordinary and exact Silk Touch loot and three zero-drop cases, then verified
all placed states and the furnace output after restart. The first run exposed
a legacy loot predicate and overly broad regex; both were corrected before
this passing run.

### Decorative slabs

All six released slab IDs have their complete six-state layouts, including
top, bottom, double and waterlogged variants. The source JAR supplies 16
additional recipes and six loot tables (57 recipes and 25 block IDs total).
The released loot tables return one slab even for a double; this unusual
behavior is preserved. The exact artifact audit checks the three model
references per family, recipes, loot and mining tags against release 2.2.4.

`legendary-monsters-slabs.txt` passed at source commit `ac908148`,
server cache `690f7e68c198`, debug MMC SHA-256
`F245162EDA63B43E0505AC02176111E715A7E7BC527C8BB47813921A062F3696`
(595310 bytes), port 25720, seed 20261126. All six IDs registered; the
bot placed and merged two Enderstone slabs in survival, found zero
remaining held slabs, verified one source loot drop from the double,
placed a waterlogged upper Ancient Dripstone Tile slab, unlocked two
released recipes, and verified both states after restart.
Actual client textures, sounds, map color and mining timing remain to be
compared with the original; stairs, walls and custom blocks remain separate.

### Decorative stairs and walls

Six stair families (480 states) and six wall families (1944 states)
now use the host's native vanilla shape behavior. All 240 dry stair
model variants match the pinned release's rotations, and the wall
multipart model references match the original. The 35 additional recipes
include the source's misnamed `stonecutter_enderstone_brick_pillar`
recipe, which outputs a wall. The artifact audit verifies 37 block/item
model pairs, 92 recipes, block loot and mining/wall tags.
The source does not ship a vanilla stairs tag; no extra tag is invented.

`legendary-monsters-stairs-walls.txt` passed on shared server
`3ee0ee25c315` using the debug package (621037 bytes, SHA-256
`4EC5B5FF23991C38971FE2DFD7DB076CE48A4C90803EA171E3D90CDBD5A3348B`)
with seed 20261126 and port 25720. The v2 scenario verified all twelve
registrations, stair placement/consumption, corner formation and reset,
wet upper stairs, tall/low wall arms, pane connection, waterlogging,
client carrier/display packets, exact wall loot, recipe unlock and
restart. The first run used two separate startup-log assertions and
incorrectly required an absent source tag; v2 corrected both.
Graphical assets and actual mining timing remain manual checks.

The Ancient Sandstone Shard drop, Corrupted Soul and both Somber Key parts
now preserve their original English hover text through vanilla item lore.
The source's rich gray/italic styling needs a richer text-component path in
the host; the current protocol implementation carries the original text.

The source's plain `VoidSwordItem` now works as an Epic vanilla sword with its
original VOID tier: 1100 durability, enchantability 25, 5 attack damage,
−2.4 attack speed and repairs using Dinosaur Bone. Its source class contains
no independent action callback; the ordinary stock-client swing and block
interactions are supplied by the compatible sword carrier.

The original `chorus_blade` also uses the VOID tier (1100 durability, normal
rarity, Dinosaur Bone repair). Right-click performs up to **ten** randomized
landing attempts in a five-block X/Z radius, maintaining Y and requiring an
air block directly above a non-air floor. Every attempt sequence triggers the
source 60-tick cooldown and the vanilla Enderman teleport sound, including
when no safe landing exists. The source's two English tooltip lines are
preserved. `legendary-monsters-chorus-blade.txt` exercises the stock client
item-use path, movement, cooldown and restart. The implementation uses the
existing generic `Player::teleport` ABI, which performs a real player
teleport; live protocol and graphical-client behavior remain to be verified.

The source `entity_warper` is a Rare right-click item that pulls every
eligible entity whose bounding box intersects an **8×8×8** cube around the
holder, excluding dropped items, armor stands and the user. Targets are
teleported nearest-first, with End Rod particles and an Enderman sound per
target. A 140-tick cooldown starts only when a target is found. Player
targets use `Player::teleport` to send proper client movement. The source's
two English tooltip lines are preserved. Offhand-only item wear per target
is currently unavailable because the generic `UseItem` context does not
expose which hand triggered the callback; mainhand behavior is implemented.

The original `music_disc_advance`, `music_disc_obliterator` and
`music_disc_possessed_paladin` are registered as nonstacking Epic jukebox
records. Each uses the original 176-, 105- or 121-second song, comparator
signal **15**, and source translation key. The source datapack song
definitions are adapted to 26.3's direct sound-event holder under
`resources/data/legendary_monsters/jukebox_song`;
licensed sound files must be supplied from the original mod archive. The
`legendary-monsters-discs.txt` scenario exercises all three records and
jukebox state after a full server restart; all checks passed in W9's
`w9-legendary-discs-freshpack-v4` run.

Two source-matched Enderitium recipes and two additive vanilla item tags
are packaged as data. The shapeless ingot-to-gems recipe was executed through a
player inventory (1 ingot produced 9 gems). The shaped nine-gems-to-ingot
recipe was executed through a crafting table (9 gems produced 1 ingot), with
ingredient consumption and restart inventory persistence verified.

The two source-matched salvage recipes turn a Knight's Sword Blade Half into
one iron ingot and a Long Stick Half into two sticks. The salvage scenario
passed both transactions and inventory persistence.

The Enderitium sword and pickaxe now have working vanilla-compatible equipment
components and diamond/netherite smithing upgrades. The survival
`legendary-monsters-combat-repair.txt` scenario passed against the previously
compiled November 27 development server and package: diamond ore mining yielded
one diamond and one durability damage; a sword critical hit reduced a ravager's
health from 100 to 88.75 and consumed one durability. An anvil rejected a
diamond, then consumed exactly one Enderitium ingot to reduce a damaged pickaxe
from 1000 to 388 damage (2450 maximum). The repaired item and remaining ingot
survived a full restart. This is protocol-bot evidence, not a graphical test.

### Ancient Stronghold encounters

Native **Ambusher** and **Spiky Bug** are registered with stock-client-visible
spider and silverfish carriers, respectively. Their target selection, timed
melee and frontal attacks, fall/projectile immunities, Ambusher's
three-Spiky-Bug death reinforcement, and one-item entity loot tables run on
the server. The original 2.2.4 release's Ambusher drop is one
`chiseled_ancient_dripstone_shard`; the Spiky Bug drops one `ancient_spike`.
Spiky Bug's exact eight-tick initial windup and 16-tick subsequent attack
interval are stored in a versioned six-byte record. Leaving melee reach resets
the countdown to 16. Both stronghold mobs prioritize retaliation before ambient
player and golem targets and retain an attackable provoker even when the host's
last-hit attribution expires. Runtime target IDs never enter the save record.
These are *structure encounters*, not general biome natural spawns.

Ambusher's 15-tick attack frame is saved in a versioned seven-byte payload
on the mob and restored after world reload. Old saves retain their previous
recovery field; the original's 48-tick parameter is a look cutoff, not a
post-attack cooldown. New attacks start inside 3.5 blocks and hit at frame 8.
Selected target IDs are deliberately transient; each world and dimension
maintains independent target records. The original frontal attack explicitly
hits only the current target, even when another player or golem stands in its arc.
Idle targeting records expire without discarding the mob's saved state.
See `src/encounters.rs` for combat boundaries and
`tests/scenarios/legendary-monsters-ambusher-multiplayer.txt` for a two-bot
restart/loot fixture. The multiplayer fixture is prepared but has not yet
passed a gated server runtime.

### Wild Bomber and Chorusling encounters

Both original 2.2.4 wild mob IDs are now natively registered and spawnable
with operator commands (`/legendary bomber spawn x y z` and
`/legendary chorusling spawn x y z`). The companion `find x y z` commands
inspect live health, native identity, target and saved data.

**Bomber** uses a stock-client Creeper carrier and keeps its ordinary creeper
movement, ignition, lightning charging, 30-tick fuse and mob explosion. This
preserves the original source's radius-three fuse/explosion behavior, and the
original movement-speed override (0.4) and 35-block follow range. Its target
selector prioritizes players and iron golems ahead of retaliation, rejects Goat
retaliation, and adds the source speed-1 melee pursuit and water FloatGoal. The
source death table drops exactly
one Ancient Sandstone Shard and uniformly one to four gunpowder. The original
`PharaonsCurse` custom status effect, applied to unblocked nearby entities
before exploding, awaits shared mod-effect support. The original generic
camera shake and custom sound still await portable client presentation.

**Chorusling** uses a stock-client Wither Skeleton carrier, with 70 health,
0.5 knockback resistance, six armor, 0.1 movement speed, five attack damage
and 14 follow range, matching the release's default attributes. It attacks
players, the native AbstractFlameborn species (Wandering Eye and Flameborn
Warrior), and Snow Golems with the source priority order; retaliation keeps its
UUID and hurt timestamp across reloads. It wanders with water avoidance, floats
in water, looks at nearby players regardless of game mode, and changes its idle
facing.
It keeps its original 3.5-block reach, initial nine-tick windup and later
18-tick recovery. Its versioned 29-byte per-mob state stores the attack countdown,
4–10 tick navigation refresh, retaliation UUID and last-hurt timestamp; it
survives world reload without serializing transient world-local entity IDs. It ignores
arrow, trident, fire-in-block and fall damage. The source loot is one to three
Infected Chorus Fruits. That fruit is consumable with the correct five
nutrition, 0.2 saturation modifier and 1.6-second use time; applying the
original custom `ChorusInfection` (160 ticks) on consumption needs #1025.
Chorusling's attack now applies the registered harmful infection for 60 ticks.
The released effect overrides `applyEffectTick` but not the inherited scheduling
predicate, so its random damage/teleport helper is not called by ordinary effect
ticks. Accurate shield state and the 40-tick shield cooldown still require a
generic host extension.
The source `chorusling_attack` sound is now sent to nearby stock clients once
on entering each nine-tick swing window; audible playback requires the owner's
original licensed sound assets. The original attack also deals **8** damage
to players on Easy difficulty versus **5** on Normal/Hard. The generic world
difficulty query needed to select that amount has not been exposed by the SDK.
The released subclass also calls its superclass `MeleeAttackGoal` strike before
the custom 9/18-tick swing. That adds an immediate first-tick and subsequent
20-tick LOS-gated base melee hit; it still needs native line-of-sight and
`doHurtTarget` support.
Flame Drifter remains unavailable because it is not registered natively yet.
The Java Chorusling's 60-tick
death animation and two experience-orb reward also require a generic host
extension for complete parity.

The following dedicated stock-protocol gameplay scenarios are authored for
the exclusive shared runtime gate and have **not** yet been executed:

- `legendary-monsters-bomber.txt`: real explosion, run-away death, restart
  recovery, Ancient Sandstone Shard and gunpowder drops
- `legendary-monsters-chorusling.txt`: damage immunities, Snow Golem attack,
  versioned state across restart and Infected Chorus Fruit drops
- `legendary-monsters-wild-multiplayer.txt`: two connected players, two separate
  Chorusling encounters, per-mob state across restart and isolated death
- `legendary-monsters-chorusling-retaliation-restart.txt`: non-golem attacker
  retained by UUID across restart while a passive bystander remains untouched
- `legendary-monsters-chorusling-float.txt`: source water FloatGoal and visible
  upward motion on the stock carrier
- `legendary-monsters-bomber-multiplayer.txt`: Goat retaliation rejection,
  independent Bomber target/fuse behavior and a separate Iron Golem encounter
- `legendary-monsters-chorusling-target-switch.txt`: two survival players,
  source player-versus-golem target priority and creative-mode target switch
- `legendary-monsters-infected-fruit.txt`: survival food consumption and
  inventory persistence without a vanilla chorus-fruit teleport
- `legendary-monsters-bomber-powered.txt`: native Bomber lightning charging,
  saved powered state, and real charged explosion on restart
- `legendary-monsters-haunted-knight.txt`: native slash/spin damage, saved
  combat state, source sword-blade loot and carrier-drop suppression
- `legendary-monsters-haunted-knight-multiplayer.txt`: two independently saved
  Knights survive restart and one can die without clearing the other state
- `legendary-monsters-flameborn-guard.txt`: two source-timed melee combos,
  projectile/fall immunity, defensive block teleport, saved cooldown and gem loot
- `legendary-monsters-flameborn-guard-egg.txt`: source egg ID, blocked three-block
  placement, survival consumption, creative preservation and restart identity
- `legendary-monsters-discs.txt`: source music discs, comparator output,
  eject/reinsert and persisted jukebox record across restart

The Chorusling scenarios now force a cold arena biome and establish that the
summoned Snow Golem survives undamaged for two seconds **before** the mob is
introduced. This prevents an ambient heat death from falsely passing as a
Chorusling kill or incorrectly masking multiplayer target behavior.

### Space Station Wandering Eye encounter

The pinned source's **Wandering Eye** is a fifth native mob, with a fire-immune
Blaze carrier, 30 health, seven armor, 0.34754 knockback resistance, 20 follow
range and 0.1 movement speed. Its target priority favors retaliation and
survival players, then Iron Golems, Snow Golems and Choruslings; it avoids
other entities in the original Annihilation Team. The stock-client movement
uses native walk and look goals while idle movement uses bounded random
targets. Its 55-tick attack advances a versioned, persisted frame counter,
with a dash at frame **19** and one 180° frontal, 12-damage cleave at frame
**22**. A restart during the attack restores the original saved frame.

Wandering Eye ignores fall and suffocation damage and has a source-style
escape teleport after falling more than ten blocks: up to 15 candidate
locations with unloaded chunks rejected. Because the mob ABI does not expose
the exact vanilla `fallDistance`, downward velocity is accumulated for this
trigger; this approximation requires a real physics/runtime check. The
original 2.2.4 monster also has a 60-tick death animation and special client
model that cannot be reproduced through the stock carrier alone.

The original `wandering_eye_spawn_egg` and rare 64-stack
`bottle_of_annihilation` are registered; its entity loot is the pinned 1–3
bottles per kill. A stock splash-potion carrier can present and throw the
bottle, but **the source's projectile impact (one damage and five seconds of
fire) still needs a generic projectile-hit callback** before full combat
parity can be claimed. The original Annihilation Team entity tag is packaged.

Dedicated `legendary-monsters-wandering-eye.txt` checks two-client native
identity, frontal multiple-golem damage, rear Snow Golem control, restart and
source bottle loot. `legendary-monsters-wandering-eye-survival.txt` checks
survival-player damage and the exact saved attack frame after restart. Both
are authored and pending the new host's runtime gate.

### Warped Fungussus encounter

The **Warped Fungussus** is the sixth native species. It uses a fire-immune
Wither Skeleton carrier and matches source health **100**, knockback
resistance **1**, armor **10**, follow range **30**, movement speed **0.1**,
attack knockback **1** and melee damage **7**. Target priorities are
retaliation, survival players, Iron and Snow Golems. It remains a
structure/egg encounter outside the two original ambient biome spawn pools.

The source melee goal runs an inherited 20-tick short-range hit alongside
its own 15-tick first windup and 30-tick repeating scripted hit. The Java
code compares *linear distance* to 3 * 6 = 18 for the scripted attack,
unusually long for melee. Independent attack timers are stored in a
versioned eight-byte per-mob state, restored after restart. Each scripted
hit has a **50%** chance to teleport horizontally up to five blocks with
ten grounded candidate positions; unloaded candidates fail closed.

Source immunities include fall, lava and fire. Typed direct potion and
area-effect-cloud damage immunity, 60-tick death animation, glowing
extended-lifetime drops and 40-tick shield cooldown await generic host
hooks or original licensed client assets.

The original Warped Fungussus spawn egg is registered as the sixth non-Epic
egg. One Warped Mushroom Cap Part drops from the exact release loot table.
Dedicated survival and egg scenarios cover stock client consumption,
immunity, combat, restart and loot, pending live runtime validation.

### Collapsed Kingdom Fractured encounter

Fractured is the seventh native species: 40 health, 0.7 knockback
resistance, 18 follow range, ten armor, 0.1 movement speed, 1.3 attack
knockback and fire immunity through a stock Wither Skeleton carrier. It
prioritizes retaliation, survival players and Iron/Snow Golems, excluding
the source Possessed Armor Team from its targets and frontal cleave.

Its original 1.75-second attack uses a **35-tick** animation, dashes at
tick **5**, then hits a 180-degree cone at tick **11**: radius 1.75,
vertical reach three, and 14 base damage plus one default source config
increment, totaling **15**. The native attack frame survives restart.
The original also ignores fall and suffocation damage. Its source has
no entity loot file; an explicit empty native-kind table prevents
ordinary Wither Skeleton coal/bones from leaking into the drop pool.

The original spawn egg and Possessed Armor Team tag are packaged.
Dedicated survival and stock-client egg scenarios check combat, elemental
immunities, persistence and empty loot. Custom ghost particles, stripping
target buffs on hit and 30-tick shield disable still need generic host
effects; the death animation needs licensed client assets.

### Space Station Flameborn Warrior encounter

Flameborn Warrior is the eighth native species. Its source attributes are
50 health, 20 follow range, four armor, 0.3 knockback resistance, 0.1
movement speed, 0.5 attack knockback and ten generic attack damage. It
is fire-immune and has a stock Wither Skeleton carrier for the original
three-block-tall animated enemy. It follows the original Annihilation Team
alliance and retaliates against players, Iron Golems, Snow Golems and
Choruslings.

Two independently randomized source attack families have both of their
visual variants represented. The **49-tick** single combo dashes at frame
**13** and strikes at frame **16**. The **62-tick** double combo repeats
at frames **31** and **34**. The scripted cone hits for **12** damage,
and the second attack sweeps four blocks vertically, versus two for the
first. Source 20%-chance single and double goal choices, next-variant
selection, active frame and inherited Flameborn fall-teleport state are
saved for each native mob through world restarts.

Its original egg and exact entity loot (**1–2 Enderitium Gems**) are
registered. Custom projectile dodge/teleport requires a typed projectile
damage callback; arrow and trident damage are already refused. The
original special attack animations/sounds require licensed assets. Two
survival, loot, egg and restart scenarios are staged for the runtime gate.

### Fractured Apostle encounter

The ninth native species is the **Fractured Apostle**. The pinned source
gives it 50 health, 10 armor, knockback resistance 0.7, movement speed
0.1, 18 follow range, attack knockback 1.3 and attack damage 11, with
the original Possessed Armor Team ally exclusions. It uses a fire-immune
Wither Skeleton carrier for the stock Java client.

The original has two independent 40%-chance attacks. Within 3.5 blocks
it uses a **38-tick** melee animation, dashing at tick **10** and dealing
**14** damage to a 180° frontal cone at tick **13**. Between four and ten
blocks it performs a **40-tick** summoning animation with its spell cue
at tick **8** and Phantom Dagger release at tick **18**. Both attack
frames and the selected attack mode are saved through server restarts; entity
IDs are never persisted, since they can be reassigned after reload. Both
Fractured and Apostle transparently read older v1 saves and upgrade to a
versioned combat-only v2 state on their next saved update. Its
source spawn egg and original Possessed Armor Team tag are registered.
The original Fractured Apostle entity loot table **does exist**: 0–2 Books
and 0–4 Paper, independently rolled. The native table now preserves these
source drop quantities and suppresses unintended Wither Skeleton carrier loot.

The Phantom Dagger needs a generic projectile-body collision callback
and rehoming lifecycle: the source dagger tracks its target, slows to
0.75 velocity each tick, hits for four damage and retires after fifty
ticks. The spell windup currently produces its cues but does not
simulate an unavoidable hit. A typed projectile API and the original
30-tick shield disable are required for full encounter parity.

### Thirteen original spawn eggs through ordinary block interactions

The pinned 2.2.4 registered chorusling, ambusher, spike_bug, bomber,
wandering_eye, warped_fungussus, fractured, flameborn_warrior,
fractured_apostle, dune_sentinel, haunted_guard, haunted_knight and
flameborn_guard spawn eggs. All thirteen original IDs
now resolve through
`src/eggs.rs` to their registered native creatures, with the exact original
`spike_bug_spawn_egg` spelling despite the entity being `spiky_bug`. Spike Bug
is the only Epic egg; the others have ordinary rarity. Each uses a vanilla egg
carrier visible to stock Java clients, with original custom model paths.

Right-clicking a block spawns the native, persistent mob in a loaded collision-
free column. Chorusling reserves three empty block positions and Ambusher two;
obstructed placement fails without spending an egg. Successful survival use
consumes one egg; creative use does not. All spawned mobs carry their native ID
and state through restarts. The dedicated
`legendary-monsters-spawn-eggs.txt` scenario exercises blocked placement,
consumption, creative use, Epic rarity, the original four wild species, and restart
recovery. It awaits the shared runtime gate. Other unported creature eggs
remain unregistered until their native mob types exist.

### Ruined Pyramid Dune Sentinel encounter

The tenth native species is **Dune Sentinel**, source ID
`legendary_monsters:dune_sentinel` (the original Java registry alias is
`BlastCannon`). It is a stationary 170-health creature with 16 armor,
movement speed zero, 30-block follow range, and high resistance to both
ordinary and explosion knockback. Its stock-client Iron Golem carrier is
controlled by native goals, not vanilla golem combat. The native selector
prioritizes retaliatory targets and survival players, then Iron and Snow
Golems. The original Dune Sentinel does **not** have a natural biome-spawn
modifier; the registered `dune_sentinel_spawn_egg` and `/legendary dune
spawn/find` make this Ruined Pyramid encounter accessible for now.

The 3.5-block melee uses the original nine-tick initial windup, 18-tick
recovery, 4-by-3-block area slam and five-block radial knockback. Independent
per-mob melee/ranged cooldowns are saved in a versioned nine-byte `LMDS`
state, surviving restart without entity-ID reuse. Original immunity includes
fire-in-block, falling, arrows, tridents, explosions and mob projectiles.
The release's loot table drops exactly one Crystal of Sandstorm.

**The original owned BombEntity ranged projectile and delayed Evoker Fangs
rings are still missing**: they need collision/owner and delayed-spawn hooks
from the shared host. Dune Sentinel's melee, source loot and egg are
implemented, but full attack parity is not established. The source also
applies difficulty-dependent direct-hit damage and 40-tick shield disable;
both await generic host interfaces. The dedicated
`legendary-monsters-dune-sentinel.txt` and
`legendary-monsters-dune-sentinel-egg.txt` scenarios include damage immunity,
multitarget slam, recovery after restart, blocked egg placement and loot;
they have not yet been run through the exclusive runtime gate.

### Collapsed Kingdom Haunted Guard encounter

The eleventh native species is **Haunted Guard**, original ID
`legendary_monsters:haunted_guard`. It uses a stock-client Wither Skeleton
carrier and source health **50**, armor **10**, knockback resistance **0.7**,
follow range **18**, movement speed **0.1**, attack knockback **1.3**, and
base damage **11**. Players, Iron Golems and Snow Golems are targeted with
original goal ordering; retaliations can select other nonallied living mobs.
The shared target selector uses Player priority 1, HurtBy/Iron Golem priority 2
and Snow Golem priority 4, retaining the active goal when a challenger has equal
priority. Both melee sweeps include living non-allies even when a player is in
creative or spectator mode, matching the source `isEnemy` filter.
Its independent wander and watch goals use native pathfinding and preserve
source player-facing behavior. The original Possessed Armor Team is protected
from friendly fire.

The source's straight-line swing runs for **53 ticks**: it captures the target
position at frame 13, dashes at frame 17 and deals **14** damage along a
forward corridor at frame 20. The **90-tick** two-hit combo dashes at frames
21 and 49 and delivers **14**-damage 180° frontal sweeps at frames **24** and
**52**. A versioned per-mob `LMHG` v3 state preserves animation mode/frame,
selected armor variant, cooldown and **double-precision target position**
across world saves, including coordinates near Minecraft's world border.
Earlier v1/v2 snapshots are read and upgraded; no world-local entity ID is
serialized. The original chance-based goal
selection is reproduced with deterministic per-mob sampling and cannot
restart an animation or duplicate a strike after reload.

The source base loot drops exactly one `long_stick_half`. In addition,
`HauntedGuardEntity.die` spawns extra variant-specific Iron Ingots, Gold
Ingots or Diamonds. The native death callback preserves its unusual behavior
of drawing a new randomized bound at *every* loop iteration. Each of the
three source variants and its source `haunted_guard_spawn_egg` are registered,
including a three-block-high collision check.

The optional native structure-entity callback reads the original `texture`
variant and `is_Sleep` NBT. The source-authentic priority-one sleep goal
immobilizes state 4, while the priority-zero `IAttackGoal` wakes the mob
when its live target is within ten blocks: state 5 runs for exactly 15 ticks,
tracks target look direction, and returns to normal combat. This awakening
phase is also persisted in v3 `LMHG` rather than lost on restart. Licensed
structure sleeping/awakening visuals, shield disable,
custom client texture, 60-tick death animation and glowing/long-lived
bonus drops remain incomplete. The 3D client visuals require properly
licensed assets; the other hooks need generic host behavior. The three
dedicated `legendary-monsters-haunted-guard{,-egg,-multiplayer}.txt` scenarios
test real melee, per-variant state, bonus loot, survival egg use and
two-client restart isolation. They are prepared but not yet runtime passed.

### Collapsed Kingdom Haunted Knight encounter

The twelfth native species uses a Wither Skeleton carrier with source 50 health,
5 armor, 0.7 knockback resistance, 18 follow range, 0.1 speed and 11 base damage.
Its 39-tick slash strikes at frame 15; the 65-tick spin strikes at 14 and 36.
The parry opens after frame 5 of its eight-tick windup, lasts through the
26-tick ready phase and transitions to a failed 12-tick recovery or a successful
28-tick counterattack (13 damage at frame 8). Slash damage is blocked through
frame 13. The ten-byte LMHK v2 state stores mode, frame, texture and path-repath
delay, including
structure NBT texture, without persisting temporary entity IDs. The exact
source egg and one sword blade half loot table are registered; source variant
bonus items use the real item spawn API. The dedicated scenario probes melee,
reload and death loot; runtime execution remains pending. Exact stun, loot
rule gating, camera shake, custom visual effects and model size remain open.
It shares the source Player(1), HurtBy/Iron Golem(2), Snow Golem(4) target
priorities with Haunted Guard and keeps an equal-priority active target.

### Space Station Flameborn Guard encounter

The thirteenth native species uses the source 1x3 fire-immune Wither Skeleton
entity type and its original `flameborn_guard_spawn_egg`. It has 60 health,
8 armor, full knockback resistance, 20 follow range, 0.1 movement speed and
0.5 attack knockback. Its target selector prioritizes survival/adventure
players, Iron Golems, Snow Golems and Choruslings, while HurtBy retaliation can
select any living non-ally. The 40-tick single sweep dashes at frame 13 and hits
at 16; the 60-tick double sweep dashes at 15 and 28 and hits at 18 and 31. Each
hit is a 180-degree, 3.25-block, 12-damage sweep.

After its block cooldown expires, a scaled incoming hit above one damage while
idle starts the 26-tick block state. It rejects damage through frame 14 and
teleports four blocks behind its current target at frame 11, then starts a
60-tick block cooldown. Projectile damage is rejected after up to ten
collision-checked teleport attempts. Fall damage is rejected;
falling more than ten blocks triggers the inherited 15-attempt escape
teleport. The 19-byte `LMFG` state saves the attack mode/frame, next sweep,
block and attack cooldowns, fall accumulator and retaliation timestamp without
storing entity IDs. The exact one-roll 1–7 Enderitium Gem loot table and original
spawn egg are registered. Dedicated gameplay and egg scenarios are prepared
for the exclusive runtime gate.

The current ABI exposes vanilla `fallDistance`; the guard reads it directly
for its escape check. The saved legacy accumulator is cleared on tick. The
native target selector still lacks a line-of-sight query.

Incoming damage is scaled by 0.75 through the host modifier, with an exact
8-to-6 magic damage regression. The host still needs per-mob health/damage
configuration for the source multiplier settings,
the 30-tick player shield disable, original two-color egg tint, custom 1x3
collision dimensions, source teleport particles/game event/camera shake and
the 60-tick Enderman-sound death animation. The carrier supplies fire immunity
and five experience points, but its stock dimensions and death presentation
remain visible to Java clients.

Source pinning: `tools/fixtures/natural_spawns_2_2_4.json` captures exact
biome/weight/group data and registered spawn-placement predicates, including
Chorusling's `ON_GROUND` + `MOTION_BLOCKING_NO_LEAVES` End Stone floor,
two-block air clearance, Y greater than build minimum plus five, and vanilla
monster darkness tests. Bomber uses vanilla `Monster.checkMonsterSpawnRules`
with the same placement/heightmap. The class contains similarly named unused
spawn methods; the fixture follows the release's actual registered callback
bootstrap rather than those unreferenced helper methods.

### Natural spawn metadata from the pinned source artifact

The original JAR defines exactly two `neoforge:add_spawns` biome modifiers:

| Mob | Biomes | Weight | Group size |
| --- | --- | ---: | --- |
| Bomber | `minecraft:desert` | 75 | 1–4 |
| Chorusling | `minecraft:end_highlands`, `minecraft:end_midlands`, `minecraft:small_end_islands` | 3 | 1 |

Both source-matched descriptors are staged under
`resources/data/legendary_monsters/neoforge/biome_modifier/` and verified
against the **exact** release JAR with SHA-256
`5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136`.
The native SDK registers all four biome entries and the Chorusling placement predicate in `wilds.rs`. Source JSON is retained for auditing, not as a second spawn pool. Bomber uses the carrier monster spawn rules; Chorusling checks End Stone, two air blocks, world minimum height plus five, and hostile darkness. W9 runtime verification observed two natural Bombers surviving restart and no new Bombers in plains; one natural Chorusling survived restart and none spawned after replacing End Stone with stone. The initial Chorusling fixture had an obsolete startup log assertion, corrected for the next run. Ambusher and Spiky Bug remain structure-only mobs.

The native `legendary bomber find x y z` and `legendary chorusling find x y z`
diagnostics accept an optional `radius` (1 to 128 blocks) for testing natural
populations. Existing omitted-radius calls keep their old local 12-block
search. `legendary-monsters-natural-{bomber,chorusling}.txt` stage a flat
source-biome arena, observe native identity after weighted spawning, restart,
then replace the biome or required floor to prove the negative placement rule.
These probabilistic scenarios have been exercised in live positive, restart
and negative-control runs; see the integration record for scope and limits.

Remaining work includes custom weapon actions, other item metadata, remaining food,
shields, other spawn eggs, additional blocks, the other living entities,
bosses, projectiles, structures and worldgen. The generic item carrier table
cannot express every original item property; compilation by itself does not
establish Java parity.

## Build and check

From the repo root, run:

    cargo fmt --package legendary-monsters --check
    cargo clippy -p legendary-monsters --all-targets -- -D warnings
    cargo test -p legendary-monsters
    powershell -NoProfile -File scripts/pack-mod.ps1 -Crate legendary-monsters

This builds target/mods/legendary-monsters.mmc with a manifest and a platform
library. For runtime verification, use the shared server/bot binaries and run:

    powershell -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/legendary-monsters-materials.txt -RunDir run/legendary-monsters-m1 -Port 26060 -Fresh

All three scenarios **passed** on shared engine d6e5e8d560 (ABI 1):
legendary-monsters-materials.txt verifies registration, recipe availability,
/give and restart, legendary-monsters-crafting.txt executes the shapeless
recipe, and legendary-monsters-crafting-table.txt executes the shaped recipe
with save/restart and consumed-ingredient checks. Some content-pack
assets still render as placeholders. Runtime parity against the original
NeoForge 2.2.4 mod is **not yet established**.

The salvage scenario also passed on that shared binary. The epic-materials
scenario requires a newer server exposing `moddedmc:item_defaults` v1 and
passed on the November 26 bounded-slabs test binary: both 65-item grants
split into 64 + 1 and survived restart. Verify purple item names in a real
stock client; the headless inventory test does not inspect tooltip colors.

Optional source-artifact audit (standard Python 3 library only):

    & "$env:LOCALAPPDATA\Programs\Python\Python314\python.exe" mods/legendary-monsters/tools/audit_artifact.py --jar cache/legendary_monsters-2.2.4-MC-1.21.1.jar --decompiled D:/mc-ref/legendary-monsters-2.2.4-decompiled/net/miauczel/legendary_monsters/item/ModItems.java

It requires the exact original JAR hash and compares item constructors, model
paths (including the original spawn eggs), recipe payloads, tag subsets,
the two natural-spawn biome modifiers,
registered spawn-placement metadata and all native-encounter loot tables
without copying restricted assets.

See docs/ws/legendary-monsters.md and docs/ws/legendary-monsters-inventory.md
for the full version-pinned inventory, constraints, remaining scope and ABI dependencies.

## Atmospheric Boots and Blastproof Helmet (2026-12-03)

The release's worn armor damage event multiplies fall damage by 0.5 for
Atmospheric Boots and both explosion damage IDs by 0.65 for Blastproof
Helmet, before ordinary armor mitigation. The port uses the native worn
equipment hook and exact slots, plus the released material attributes,
crafting inputs and trim membership. The source constructors do not
specify durability; the non-damageable paper carrier avoids inheriting
vanilla armor durability. Original wearable geometry and tooltip styling
remain client gaps.

The gated debug package (703053 bytes, SHA-256
`0F51277096D53FA3DDF557A8FDA742579F36B9F634BAADE0E5B9D510E27FEA5F`)
passed the fresh/restart `w9-legendary-protective-armor-v2` scenario on
server `c08190672687`: both crafted item identities and consumed inputs,
fall damage 10 versus 5, explosion damage 6.344 after ordinary armor,
other damage unaffected by the special ability, attributes and repeated
damage checks after restart. The v1 fixture had two early inventory
queries and an invulnerable join-time hit; v2 uses shift-click, polling
the inventory and a three-second reconnect delay. The release audit
passed with 103 recipes and 70 standalone item-model paths.

## Passive armor (2026-12-03)

The 2.2.4 artifact registers Shulker Helmet, Chorus Mask, Mossy Chestplate
and Withered Ribcage as direct ArmorItem subclasses. The released
Shulker tick and pre-damage handlers remove levitation when worn; the
native damage hook executes earlier in the damage pipeline. The Mossy
and Withered tick handlers remove poison and wither respectively: the
separate instanceof ModArmorItem checks in both are false for these
registered classes, so they do not grant night vision. Chorus Mask's
private effect helpers have no registered caller. Do not treat tooltip
claims about Chorus Infection or retaliatory wither as executed behavior.
The actual Mossy key-triggered poison cloud remains to be ported.

The exact released crafting recipes (including the misspelled
`withered_ripcage` recipe ID), armor material components, fire resistance
for the ribcage, and applicable trim tag entries are registered. Original
wearable geometry, tooltip presentation and the source's unconditional
isEnchantable override are not proven on the stock client.

The debug package (706606 bytes, SHA-256
`1B4DAD1AE432A30F5B8F07CF01475782D1A578F4B3F306B56C64D494224416A0`)
passed `w9-legendary-passive-armor-v1` on `c08190672687`:
all four crafting outputs and inputs, slot-specific attributes and
carried/worn effect controls, no invented night vision, preservation
of unrelated effects, and restart persistence. The independent release
artifact audit passed with 107 recipes and 74 standalone model paths.

## Chorus Infection (2026-12-03)

The fresh/restart scenario `legendary-monsters-chorus-infection.txt` passed
in `run/w9-legendary-chorus-infection-v2` on server `c08190672687`, using
the debug package (712591 bytes, SHA-256
`F87363E665C500AB1880D353F4C663E191E55119CADF314B95B47B8A45CAC987`).
A real Chorusling strike applied the registered effect, which expired after
the attacker was removed. A separate long-duration instance preserved the
target's health and position, survived restart and was removed by effect clear.
The first scenario incorrectly required a serialized zero amplifier and used
the effect command, which does not resolve this custom ID; v2 uses native NBT
and the actual attack. Custom client icon and fruit completion remain open.

## Rights

See LICENSE.md. Do not bundle the original restricted assets or
copied unreviewed data files in this public Rust package.
