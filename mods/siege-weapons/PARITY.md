# Siege Weapons 0.2.5 release inventory (#202)

Reference: pinned Forge 1.20.1 release, Modrinth wtETPu9o, verified artifact
hash in PORT-STATUS.md. No original assets or decompiled implementation are
redistributed. "Native" below means implemented and unit-tested, not a
claim of live client acceptance. The coordinator owns package and scenario runs.

## Registered content

All identifiers below are in the siegeweapons namespace.

| Release registration | Native implementation and residual gap |
| --- | --- |
| siege_table_block (block and item) | Registered with a custom block entity and a native inventory menu with six recipe controls, paid jobs, progress and world output. Named placement items set a persistent menu title. Items and machines both publish from the exact saved job transition. Original client layout and geometry remain open. |
| catapult_item, ballista_item | Registered, stack limit one; deploy already drawn at the nearest block or fluid hit plus one vertical block, with release yaw offset and entity-place event. The air-use trace uses the host outline and fluid shapes. The hand debit and actor publication share a durable decision. Accepted use increments the item statistic. Exact collision context remains open. |
| fire_pot_item, explosion_pot_item | Registered with one-item carriers; separate vanilla display models. |
| cobble_cluster_item, ballista_projectile_item | Registered, 64-stack carriers; ammunition and pickup logic present. |
| catapult, ballista | Persistent native actors, movement, draw/trigger/load/fire, aiming, repair and health. Native attacks, projectile and explosion damage, names, non-player drivers and dismount are wired. Physical carriers now receive the native environmental tick and block contacts. Original entity registry identity and animation remain open. |
| transport_cart, small_horse_cart | Persistent native actors, release movement, horse attachment and 54-slot managed horse-cart storage. The transport cart has zero slots in the release. Root horse-cart destruction journals the actor, archive removal and all stored drops together. Inventory automation and live acceptance remain open. |
| catapult_projectile, catapult_cluster_projectile, catapult_fire_pot_projectile, catapult_explosion_pot_projectile | Native projectile variants with swept contact, drag, gravity, dispersion, decay, water and fire logic. Native MOB explosions use the pre-movement center, current power and ammunition fire flag and include physical actors. Zero-power cobble and pot blasts still emit the native explosion event. Oversized blast powers and exact collision dimensions remain open. |
| ballista_projectile | Native bolt with impact-speed damage, critical bonus, pierce, rejected-hit bounce, embedding/dislodging, scoreboard admission, Punch I and journaled no-overflow recovery. Exact vanilla arrow shape and remaining native side effects require host support. |

The source has no registered cart items, cobble-shot item or repair kit; the four
additional native items are stock-client interaction bridges. They are not
upstream registrations. Native carriers use minecraft:interaction rather than
adding client-incompatible entity types; registry/command/visual parity requires
the companion/client actor identity path.

## Recipes, loot and configuration

| Release content | Status |
| --- | --- |
| Single packaged shaped recipe: siege_table_block | Native recipe preserves ingredients and uses the engine's c:chests/wooden tag (chest and trapped chest). |
| Siege table catapult (8,500 ticks), ballista (4,000), bolt (30), cluster (10), fire pot (30), explosive pot (30) | Exact six-product material requirements, declared output counts, entity/item output identities, main-inventory debit planning and serializable loaded-tick job state are implemented in `siege_table.rs`. The six substitute ordinary crafting recipes have been removed; these products use the timed table. The release advertises three bolts but its completion path spawns one default bolt stack. Catapult and ballista spawn entities rather than item stacks. |
| Transport cart (5,500 ticks), small horse cart (1,500) | Unused source recipe constants: respectively 2/1 chests, 8/4 oak logs, 32/16 oak planks, 4/1 leads and 16/16 iron nuggets; each declares one output. Neither is selectable or has an output factory in the released six-product table enum. Native cart items use independent recipes. |
| Loot tables | Zero packaged upstream loot-table JSON files. Lethal horse-cart damage with entity drops enabled plans every exact stored stack for the actor/archive discard journal; a rejected decision retains the entire claim for retry. Creative crouch removal and disabled entity drops erase the claim without item publication. Empty vehicles have no break drop. |
| catapultHealth (600), ballistaHealth (200), catapultCobbleClusterDamage (25), catapultCobbleDamage (65), ballistaProjectileDamage (20) | JSON keys accept 0..1453. Valid live reloads update the health maximum and clamp current health, never healing by increasing the maximum. New projectiles capture the configured damage profile. |
| catapultCobbleDestruction (2.5), explosionPotDestruction (3.5), firePotRange (2) | Configuration accepts blast 0..64 and the release fire range 0..1453. Large fire spreads save their cursor and process loaded columns in bounded batches. Catapult-fired explosive pots use fixed power 3.5, matching the release's owner-taking constructor; restored pots use the configured factory power. Blasts above 64 still need a bounded host operation. Invalid startup files fall back to defaults; invalid live reloads retain the previous snapshot. |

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
the arm starts moving. Catapult terrain impacts select the release's vanilla sound by ammunition; living-owner entity contacts play the release explosion cue and water entry plays the splash once. Attached horses gallop at the release's grounded, speed-dependent cadence. Original custom samples, exact ignition sounds and particles remain open. Native ignition and projectile shoot/land game events are wired.
The optional hash-pinned local audio staging script can populate a private
asset archive with the 23 released definitions, 28 samples and corresponding
subtitles. The packer explicitly replaces the native fallback registry only
when requested; the trebuchet alias is retained. Original samples are never
committed. Permission to serve them and client playback verification remain
operator/coordinator responsibilities. See PORT-STATUS.md.

## Remaining mechanic inventory and queue dependencies

The projectile water test uses actual fluid height and the release body size;
catapult rounds resolve a single entity or terrain contact per loaded tick.
These changes still need coordinator gameplay verification.

| Mechanic | Concrete residual work |
| --- | --- |
| Source ammo/repair use directly on actor, including vanilla cobblestone, iron nugget + plank, name tags and interaction priority | Direct main-hand use captures exact held and plank snapshots; actor tick commits the guarded slots and payload together outside the host's staged hand callback. Mounted ballista loading uses the same transaction; ammunition is spent even in creative, and air use no longer selects nearby weapons. The legacy cobble-shot bridge is registered but not accepted as source ammunition. Names persist in the actor payload and are restored on load. Loading, repairs and naming use journaled exact player-slot and actor swaps. Runtime verification remains open. |
| Timed table craft, recipe input quantities, output, busy state, interruption and restart | Selection, exact inventory debit, loaded-tick progress, read-only recipe displays, item/entity output above the table, close-without-cancellation and break-without-refund are wired. Completed jobs journal block-to-actor or above-table item publication, with the release item launch velocity. Each viewer can browse independently. Closing an idle view saves that selection against its table incarnation. The original layout remains open. |
| Team friendly fire including 0.2.5 fix, left-owner rules, vanilla explosion and arrow handling, hit/ignite events, portal ignition and large radius | Native scoreboard admission through siege driver seats and native vehicle controllers, persisted owner clearance, Punch I, resistance/exposure/knockback explosions, native adjacent and fixture ignition, and the air-or-snow-tag floor transition are wired. Ballista impacts send the native hit sound, player hit notification and 200 terrain particles. Embedded bolts clear critical and piercing state. Large already-loaded fire pot ignition sweeps resume from a saved cursor. Oversized blast radii, exact remaining arrow side effects and portal runtime verification remain open. |
| Vehicle push, gravity/fall/fire, attacks and death, collision, seat/dismount positions, NPC aiming/driver input, horse positioning/AI, inventory automation | Native damage and projectile admission, blast exposure, stable driver/horse seats, yaw-relative offsets, NPC input, collision movement, gravity and nearby living-entity push are implemented. Registry-key-based cactus, freezing, hot-floor and thorns immunity and the twenty-tick in-fire/on-fire cadence are applied before actor mutation; other accepted damage is unscaled. Lethal cart damage takes precedence over creative crouch discard; root cart removal and archive disposition use the subsequent tick's durable decision. Repairs are exact-target interactions with wood-hit/place sounds after commit; the registered repair-kit bridge remains a direct-use alternative. Native equine class admission, AI suspension while hitched, gait and release on dismount are wired. Physical actors receive native environmental ticks, and damaged chassis emit smoke below half health. Tag-based immunity, inventory automation and runtime verification remain open. |
| Cross-save item conservation (held stack, machine, projectile, cart archive, player/cursor, destruction/drop) | Journaled embedded-bolt recovery and near-stopped bolt drops, cart contents drops, managed cart inventory changes, table debit and machine output are wired. Machine launches use actor transaction v3 to consume a loaded round, replace its index record and publish the entire projectile batch together. NPC-mounted launches preserve the exact serialized passenger tree in that same decision. Horse-cart destruction checkpoints serialized passenger dismounts, then uses archive-discard v2 for the root actor, archive and outputs. Held-stack placement and above-table item output use the transfer journal. Crash-injection and concurrent acceptance remain open. |
| Source models, animation, HUD/menus, mouse-wheel range, smoke/wheel effects, exact sound files/timing, localization and original identity | The stock display assemblies render the weapons, including a gunner-only trajectory preview (R by default) and low-health smoke. Original geometry, camera/menu behavior, scroll range, wheel animation and audio fidelity require the companion and authorized assets or independent replacements. |
| Gameplay verification | siege-runtime: coordinator builds and runs the two revised automated scenarios and the full scenario inventory in scenarios/siegeweapons.md, including new config and audio cases. |

Unit checks cover the state machines, projectiles, collision helpers, carts,
inventory archive, config bounds/profile persistence, sound event coverage and
recipe registrations. Host-dependent acceptance rows remain explicitly open.
