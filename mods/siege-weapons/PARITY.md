# Siege Weapons 0.2.5 release inventory (#202)

The reference is the pinned Forge 1.20.1 release on Modrinth (`wtETPu9o`).
[PORT-STATUS.md](PORT-STATUS.md) records the verified artifact hash and license.
The package uses independently authored code and resources.

## Registered content

All identifiers below are in the siegeweapons namespace.

| Release registration | Native implementation and residual gap |
| --- | --- |
| siege_table_block (block and item) | Registered with a custom block entity and a native inventory menu with six recipe controls, paid jobs, progress and world output. Named placement items set a persistent menu title. Items and machines both publish from the exact saved job transition. The companion supports the release workshop background, inventory coordinates, recipe browsing controls, material-dependent craft button, progress bar and rotating recipe models when the authorized art is packaged. The independently drawn layout remains available without release assets. Live visual comparison remains open. |
| catapult_item, ballista_item | Registered, stack limit one; deploy already drawn at the nearest block or fluid hit plus one vertical block, with release yaw offset and entity-place event. Air use uses the host native outline with any fluid. The hand debit and actor publication share a durable decision. Accepted use increments the item statistic. Exact collision context remains open. |
| fire_pot_item, explosion_pot_item | Registered with one-item carriers; optional released item geometry and context transforms, with vanilla fallback models in the default package. |
| cobble_cluster_item, ballista_projectile_item | Registered, 64-stack carriers; ammunition and pickup logic present. Optional released item geometry and context transforms. |
| catapult, ballista | Persistent native actors, movement, draw/trigger/load/fire, aiming, repair and health. Native attacks, projectile and explosion damage, names, non-player drivers and dismount are wired. Physical carriers now receive the native environmental tick and block contacts. Chassis wheels turn with travel and the catapult arm follows the draw state. The release IDs are registered for server summons and selectors. The companion protocol uses the compatibility carrier. |
| transport_cart, small_horse_cart | Persistent native actors, release movement, horse attachment and 54-slot managed horse-cart storage. The transport cart has zero slots in the release. Root horse-cart destruction journals the actor, archive removal and all stored drops together. Native block hoppers exchange one item with the horse cart through the same exact archive as open views. The block hopper transfer and restart scenario passed. Dropper pushes and hopper minecart pulls use the same journal and passed their runtime scenario. |
| catapult_projectile, catapult_cluster_projectile, catapult_fire_pot_projectile, catapult_explosion_pot_projectile | Native projectile variants with swept contact, drag, gravity, dispersion, decay, water and fire logic. Native MOB explosions use the pre-movement center, current power and ammunition fire flag and include physical actors. Zero-power cobble and pot blasts still emit the native explosion event. Blast powers through 1453 use the native blast, with powers above 64 processed in bounded batches. The loaded-world damage checks passed at powers 66 and 1453. Exact collision dimensions remain open. |
| ballista_projectile | Native bolt with impact-speed damage, critical bonus, pierce, rejected-hit bounce, embedding/dislodging, scoreboard admission, Punch I and journaled no-overflow recovery. The host applies native block and entity impact effects, including hit-position attribution, burning arrows and non-piercing embedded-arrow counts. The server scenario confirmed the first hit, a stone-shielded target, exact embedding across restart and one-bolt recovery. Exact collision context remains open. |

The source has no registered cart items, cobble-shot item or repair kit; the four
additional native items are stock-client interaction bridges. They are not
upstream registrations. All nine release actor IDs are available for summon
and type selectors, including actors loaded from old saves. Entity packets
still use the compatibility carrier. The companion exposes the UUID-bound
logical actor ID and the original workshop/horse-cart menu IDs; the client
testkit can inspect these independently of the carrier. Actual Forge registry
entries and packet-level menu/entity IDs remain open.

## Recipes, loot and configuration

| Release content | Status |
| --- | --- |
| Single packaged shaped recipe: siege_table_block | Native recipe preserves ingredients and uses the engine's c:chests/wooden tag (chest and trapped chest). |
| Siege table catapult (8,500 ticks), ballista (4,000), bolt (30), cluster (10), fire pot (30), explosive pot (30) | Exact six-product material requirements, declared output counts, entity/item output identities, main-inventory debit planning and serializable loaded-tick job state are implemented in `siege_table.rs`. The six substitute ordinary crafting recipes have been removed; these products use the timed table. The release advertises three bolts but its completion path spawns one default bolt stack. Catapult and ballista spawn entities rather than item stacks. |
| Transport cart (5,500 ticks), small horse cart (1,500) | Unused source recipe constants: respectively 2/1 chests, 8/4 oak logs, 32/16 oak planks, 4/1 leads and 16/16 iron nuggets; each declares one output. Neither is selectable or has an output factory in the released six-product table enum. Native cart items use independent recipes. |
| Loot tables | Zero packaged upstream loot-table JSON files. Lethal horse-cart damage with entity drops enabled plans every exact stored stack for the actor/archive discard journal; a rejected decision retains the entire claim for retry. Creative crouch removal and disabled entity drops erase the claim without item publication. Empty vehicles have no break drop. |
| catapultHealth (600), ballistaHealth (200), catapultCobbleClusterDamage (25), catapultCobbleDamage (65), ballistaProjectileDamage (20) | JSON keys accept 0..1453. Valid live reloads update the health maximum and clamp current health, never healing by increasing the maximum. New projectiles capture the configured damage profile. |
| catapultCobbleDestruction (2.5), explosionPotDestruction (3.5), firePotRange (2) | Configuration accepts blast 0..1453 and the release fire range 0..1453. Large fire spreads save their cursor and process loaded columns in bounded batches. Catapult-fired explosive pots use fixed power 3.5, matching the release's owner-taking constructor; restored pots use the configured factory power. Blasts above 64 wait for the host's bounded queue. Invalid startup files fall back to defaults; invalid live reloads retain the previous snapshot. |

The mod uses server.json when present. Otherwise it reads siegeweapons-server.toml in the mod's data directory, including release files with the Siege Weapons section. See scenario 44 for nondefault startup,
reloading, legacy saves and invalid bounds.

## Sound inventory

All 24 registered event IDs have independently authored vanilla event aliases:
catapult_shot, trebuchet_shot, ballista_shot, catapult_loaded, ballista_loaded,
siegeweapon_hit, catapult_draw_0 through catapult_draw_11, and ballista_draw_0
through ballista_draw_5. The trebuchet is not a registered release entity and
has no gameplay dispatch. Loading, draw progress, accepted shots and direct
weapon hits above ten damage send the corresponding events. Draw cues follow
the source's cooldown-gated phase counter; the catapult shot cue plays when
the arm starts moving. Catapult terrain impacts select the release's vanilla sound by ammunition; living-owner entity contacts play the release explosion cue and water entry plays the splash once. Attached horses gallop at the release's grounded, speed-dependent cadence. The default package uses the vanilla aliases. Exact ignition and particle presentation remain open. Native ignition and projectile shoot/land game events are wired.
The hash-pinned optional importer stages the 23 release sound definitions,
28 samples, exact client models and textures, and four language files. It
retains the trebuchet alias in the merged sound definitions. The optional
build uses the original siege table model and extracted geometry for the
release items, vehicles, projectiles and workshop previews. The companion
implements data-driven equivalents; live playback and reference appearance
comparison remain open. See [PORT-STATUS.md](PORT-STATUS.md).

## Remaining mechanic inventory and queue dependencies

The projectile water test uses actual fluid height and the release body size;
catapult rounds resolve a single entity or terrain contact per loaded tick.
Acceptance is listed per mechanic.

| Mechanic | Concrete residual work |
| --- | --- |
| Source ammo/repair use directly on actor, including vanilla cobblestone, iron nugget + plank, name tags and interaction priority | Direct main-hand use captures exact held and plank snapshots; actor tick commits the guarded slots and payload together outside the host's staged hand callback. Mounted ballista loading uses the same transaction; ammunition is spent even in creative, and air use no longer selects nearby weapons. The legacy cobble-shot bridge is registered but not accepted as source ammunition. Names persist in the actor payload and are restored on load. Loading, repairs and naming use journaled exact player-slot and actor swaps. Runtime verification remains open. |
| Timed table craft, recipe input quantities, output, busy state, interruption and restart | Selection, exact inventory debit, loaded-tick progress, read-only recipe displays, item/entity output above the table, close-without-cancellation and break-without-refund are wired. Completed jobs journal block-to-actor or above-table item publication, with the release item launch velocity. Each viewer can browse independently. Closing an idle view saves that selection against its table incarnation. The companion workshop puts the six recipe slots, crafting action, materials and progress on one screen and retains the saved title. |
| Team friendly fire including 0.2.5 fix, left-owner rules, vanilla explosion and arrow handling, hit/ignite events, portal ignition and large radius | Native scoreboard admission through siege driver seats and native vehicle controllers, persisted owner clearance, Punch I, resistance/exposure/knockback explosions, native adjacent and fixture ignition, and the air-or-snow-tag floor transition are wired. Ballista impacts send the native hit sound, player hit notification and 200 terrain particles. Embedded bolts clear critical and piercing state. Large already-loaded fire pot ignition sweeps resume from a saved cursor. Native actor block contacts now reach target blocks and other projectile-sensitive fixtures with the live owner. Arrow rejection can preserve flight for targets that ignore deflection. Entity damage at blast powers 66 and 1453 is verified. The portal and projectile-sensitive target scenario passed; other contextual damage checks remain open. |
| Vehicle push, gravity/fall/fire, attacks and death, collision, seat/dismount positions, NPC aiming/driver input, horse positioning/AI, inventory automation | Native damage and projectile admission, blast exposure, stable driver/horse seats, yaw-relative offsets, NPC input, collision movement, gravity and nearby living-entity push are implemented. Registry-key-based cactus, freezing, hot-floor and thorns immunity and the twenty-tick in-fire/on-fire cadence are applied before actor mutation; other accepted damage is unscaled. Lethal cart damage takes precedence over creative crouch discard; root cart removal and archive disposition use the subsequent tick's durable decision. Repairs are exact-target interactions with wood-hit/place sounds after commit; the registered repair-kit bridge remains a direct-use alternative. Native equine class admission, AI suspension while hitched, gait and release on dismount are wired. Physical actors receive native environmental ticks, and damaged chassis emit smoke below half health. Native block hopper transfers use the same durable archive as player views. Physical carriers also apply the active invulnerability bypass, fire and fall damage tags through native damage admission. Runtime verification remains open. |
| Cross-save item conservation (held stack, machine, projectile, cart archive, player/cursor, destruction/drop) | Journaled embedded-bolt recovery and near-stopped bolt drops, cart contents drops, managed cart inventory changes, table debit and machine output are wired. Machine launches use actor transaction v3 to consume a loaded round, replace its index record and publish the entire projectile batch together. NPC-mounted launches preserve the exact serialized passenger tree in that same decision. Horse-cart destruction checkpoints serialized passenger dismounts, then uses archive-discard v2 for the root actor, archive and outputs. Held-stack placement and above-table item output use the transfer journal. Crash-injection and concurrent acceptance remain open. |
| Source models, animation, HUD/menus, mouse-wheel range, smoke/wheel effects, exact sound files/timing, localization and original identity | The companion binds held use to gunner trajectory preview, held-bolt loading, a sight camera with concealed hands and a two-point step per catapult wheel detent. Mount hints show the player's current bindings and fade after ten seconds. Stock display assemblies have moving wheels, draw animations and low-health smoke. With the optional authorized asset pack and GeckoLib, the companion uses extracted release geometry and server-driven vehicle/projectile poses, original workshop art and rotating previews. The released held/inventory models use data-driven context transforms. Actual packet-level registry entries and live appearance and audio acceptance remain open. |
| Gameplay verification | The focused checks passed for block hopper transfer and restart, the power 66 and 1453 damage radii, power 1453 terrain destruction, ballista embedding and restart recovery, and mounted controls in the Fabric client. The broader inventory in `scenarios/siegeweapons.md` includes config, cross-mod damage, crash recovery and audio cases. |

Unit checks cover the state machines, projectiles, collision helpers, carts,
inventory archive, config bounds/profile persistence, sound event coverage and
recipe registrations. Host-dependent acceptance rows remain explicitly open.

## Round 2 acceptance checklist

1. `tests/scenarios/siege-horse-cart-hopper.txt` verified an open cart view receiving a component-bearing item from a block hopper and another block hopper pulling exactly one item, with the same components, after restart. Round 3 adds those transfers. See the new scenario below.
2. `tests/scenarios/siege-large-blast.txt` verified the damage radius at power 66. An extended-radius run also verified damage at power 1453, and `tests/scenarios/siege-large-blast-terrain.txt` verified stone destruction beyond 121 blocks at that power. A projectile waiting for queue space saves its request. Round 3 persists accepted jobs and restores their clean-shutdown cursor. Abrupt exit replays work since the last saved checkpoint.
3. Exercise invulnerability bypass, tagged fire and fall damage, native target-block contacts, friendly-fire bounce and the Enderman rejection path. Then run the existing cross-mod damage and portal scenarios.
4. `tests/client/siege-mounted-controls.txt` passed with the Fabric companion. It placed and mounted both weapons, observed the held-use trajectory, sent a three-detent scroll and confirmed a valid held-bolt load consumed one bolt. The captured frames show the remapped G hints, a catapult chase view, and the first-person ballista sight with hands hidden. Full animation, cart and workshop appearance and audio comparisons remain open.
5. Run the existing concurrent-view, forced-crash, placement and dismount scenarios on the same pack artifact. Full Forge presentation, player-context-sensitive outline overrides, client registry IDs and unrestricted summon NBT still differ.

## Round 3 acceptance checklist

1. [Dropper and hopper minecart](../../tests/scenarios/siege-horse-cart-automation.txt)
   checks the chosen dropper slot, the open cart view and a component-bearing
   item extracted by the minecart after restart.
2. [Accepted blast restart](../../tests/scenarios/siege-large-blast-restart.txt)
   checks that the projectile is gone before shutdown and the distant terrain
   is hit after restart. It includes both clean shutdown and a forced exit
   before the terrain phase. An abrupt exit can replay effects after the last
   saved checkpoint.
3. [Release actor identities](../../tests/scenarios/siege-entity-identities.txt)
   checks summon and type selectors for all four physical vehicles before and
   after restart. The five projectile IDs use the same command registry.
   Companion logical actor and menu identity probes now exist, including late
   identity publication for restored actors. Native client registry entries
   and unrestricted summon NBT remain open.
4. The local release importer stages exact art and language bytes and the
   released audio. The importer disassembles the release's literal model
   builders into ten rigs and separate idle-preview geometry, without loading
   or executing Forge classes. The companion renders the rotating workshop
   selections and the release vehicle/projectile geometry, with server-driven
   wheel, arm, load, aim and projectile poses. The optional pack uses the
   release horse cart's six-row chest layout. The six release items also
   receive their extracted geometry and original context transforms.
   Live 26.3 client acceptance and exact audio/particle comparison remain open.
5. [Projectile block contacts](../../tests/scenarios/siege-projectile-block-contacts.txt)
   checks the bolt's native target pulse and fire-pot portal creation.
   Placement now uses the native block-and-fluid outline. Run the placement,
   contextual damage, vehicle physics, and direct ammo, repair and naming
   cases on the integrated build. Player-specific selection shapes remain open.
6. Run concurrent cart and table views and injected failure cases for
   placement, launch, table output, rider dismount, cart destruction and bolt
   recovery on the same package.


Strict SDK and Siege Weapons Clippy and 253 unit tests passed before the
final blast FFI cleanup. The integrated host type check passed at that
stage. Strict host Clippy then identified the UUID argument representation,
an automation hook lint and stale test fixtures. The branch fixes each
finding. The final Cargo rerun could not acquire a feature build slot.
The asset importer tests, scenario runner self-test, formatting, and ABI
index checks passed.

## Round 4 qualification

The branch builds the authorized release-asset package with the rotating
workshop, ten release rigs, server-driven bone poses and six released
held/inventory item renderers. Strict Siege Weapons Clippy and all 88 unit
tests passed; companion Gradle tests, importer tests and the actual pinned
release-jar extraction passed. The integrated Windows debug host built
successfully from the Train 8 base (engine
`82f91f479429349f6215dc7dd4b67594437d5eb5`), before the three-line
late-identity-publication host change. Server scenarios used that host
(SHA-256 `DA37090B1D0295F2516F974837EFEFE00989F0CD3B59D9B01B802A3C14F54584`)
and the release-rig package
(`CAB8B6A21B64059D1E7DC0D536857355BFA9EBE2682B48CE5C3575EA53A36847`).
The later item-model aliases are presentation-only and have a separately
packaged client fixture.

Passing server scenarios: named table restart, four vehicle summon IDs and
exact selector counts before and after restart, native target block pulse
and portal ignition, horse-cart hopper and dropper/minecart automation,
configured power-66 damage boundary, power-1453 terrain destruction and
power-1453 queued blast recovery after both graceful shutdown and forced exit.
The first blast runs omitted the required configuration; only the configured
runs count as acceptance. Both wave-one combat scenarios also passed, including
ballista draw, bolt damage, shielding, consumption and mounted controls,
and musket-to-catapult damage and selective fire-pot ignition. Ten of eleven
server scenarios passed. The horse-cart checkpoint scenario reached the
first injected transfer-commit crash but did not reach the intermediate
passenger-source crash on recovery. A separate recovery probe confirmed one
horse with its original UUID and equipment, both neighboring pigs, absence
of the cart and exactly one original seven-diamond stack across two starts;
the horse's expected recovery position was not confirmed. This is partial
recovery evidence, not a passing checkpoint scenario.
The identity, contact, named-table and power-66
scenarios fence their conditions with distinct storage replies so a late
generic reply cannot satisfy another assertion.

## Round 5 server qualification

The corrected hitched-horse checkpoint scenario passed on the same round-four
host and mod artifact identified above. The placement yaw now directs the
horse from entity region [2,2] to [1,2]. The observer keeps both chunks loaded
during destruction without persisting a forced load; the recovery server
freezes before loading the chunks to prevent the released horse from moving.
All three intended crash injections occurred. The recovered horse's native
Pos was [1023, 300, 1028.4999998688659], with its original UUID, saddle and
component-bearing armor. Both neighboring pigs remained, the cart was gone,
and exactly one component-bearing seven-diamond stack remained across the
subsequent restart. The native position check replaces a distance-selector
assertion that rejected the correct coordinates.

Summoned ballista bolts now use the inherited factory's two base damage and
independently retain the supplied critical, piercing and pickup flags, rather
than assuming the ballista launch profile from ownership. Creative-only pickup
removes the actor without crediting a stack. All 90 Siege Weapons unit tests
and strict Clippy passed. A live test of the new summon attributes, other
arbitrary NBT and player-specific collision context remain open.

Client acceptance is tracked by
[`siege-release-presentation.txt`](../../tests/client/siege-release-presentation.txt).
With GeckoLib 5.5.7 and Fabric API 0.166.2+26.3, the isolated client loaded
20 models and 10 animations. All 45 pre-shutdown steps passed: the four
vehicle logical IDs, the workshop menu identity, the six held/hotbar item
models, the recipe navigation click, the rotating preview captures and the
renderer-error assertion. The five screenshots were retained locally; visual
inspection confirms the released vehicle meshes, held catapult, and changing
ballista preview orientation. The harness reported its final stop step as a
save/flush failure after a client connection reset; the server console
subsequently logged `Completed save!` and `The server has stopped.` The
overall report remains FAIL rather than a clean scenario pass. Exact
Forge-reference differential comparisons, including projectile frames and
sound timing, have not been performed.
Logical identities preserve the vanilla wire carriers; this is not native
Forge registry or packet compatibility.
