# Siege Weapons native port status

## Pinned upstream and license

- Minecraft 1.20.1 Forge release: Siege Weapons `0.2.5`.
- Modrinth version ID: `wtETPu9o`.
- Pinned artifact: `siegeweapons-1.20.1-0.2.5.jar`.
- SHA-512: `e2b782b39e5209d831ea5074348120ac0ebe31b94e583fcd97e26030d2fb2c234ac8a1ad2c313c7d0738b80a3908da4ad7c21ce3214fa3da941082e19fdc111d`.
- License: All Rights Reserved. The port is independently authored; no upstream Java, textures, models, sounds, language files or other resources are shipped.

The local BUJA copy is 0.2.3 and is not treated as the parity reference. The exact 0.2.5 artifact was hash-verified in the ignored cache. The values below are behavioral observations used to author this implementation.

## Implemented in this crate

- Persistent, server-owned catapult and ballista actors, placement and single-rider operation.
- Rider-driven forward/reverse movement with collision-aware native entity movement. Source acceleration (0.01/tick), roll resistance (0.005/tick), coasting and speed caps (catapult 10 km/h, ballista 7 km/h) replace fixed per-input steps; speed is saved and launch positions use the actual post-movement carrier location (AbstractVehicleEntity.java:180–214, CatapultEntity.java:258–260, BallistaEntity.java:239–241).
- Catapult A/D turns the chassis by 0.25 degrees per tick, independent of rider look; its pitch remains level. The ballista first applies shared movement, then follows player yaw directly and clamps pitch to ±40 degrees. NPC ballista aim approaches the rider look target at the source's default 0.5 degrees per tick using the available generic input interface instead of its dedicated NPC turn/pitch setters (BallistaEntity.java:118–177). The actor yaw, saved aim and block-display pitch share the authoritative machine state. The stock interaction carrier has no native pitch setter, and the original mouse-wheel range packet is unavailable: sprint + A/D adjusts catapult range in two-point steps without steering. Native carrier pitch, original client camera/trajectory and configurable NPC aim controls remain integration gaps.
- Catapult draw/load/fire state machine, adjustable 0–100 launch range, and ballista's 100-tick redraw cycle. The catapult arm redraws even during its 30-tick firing cooldown, while state transitions remain gated (CatapultEntity.java:93–127,154–168); the partial angle persists. Both items deploy already drawn with placement yaw offset by 90 degrees, as in the release.
- Cobblestone, 12-stone cluster, fire-pot, explosive-pot and ballista-bolt ammunition.
- Projectile movement with 0.99 drag, 0.06 downward acceleration per tick for catapult ammunition, swept block-shape and entity AABB collision ordered by first intersection, owner exclusion, damage decay on piercing and bounded lifetime. Source and flowing water use the same water physics and impact suppression. Catapult shots resolve their final loaded collision sweep before expiring underwater at total age greater than 400 ticks (AbstractCatapultProjectile.java:74–121,166–189). Unavailable chunk collision data defers the remaining step unless the shot has expired; the 3,200-tick dry flight cap and cell-based fluid sample remain local approximations. Ballista bolts use arrow gravity and water drag, speed-scaled critical damage, and persistent embedded state with pickup and dislodging. New expiry regressions await compilation and gameplay validation.
- Embedded bolt recovery preflights empty main slots and matching plain main/offhand stacks using host-decoded count and stack limit. An empty offhand alone or a component-bearing stack cannot absorb a recovered plain bolt (BallistaProjectile.java:94–97; inherited arrow pickup and native inventory merge rules). The host give operation is still offer-or-drop; atomic no-overflow pickup under concurrent inventory changes and crash conservation remain host-dependent.
- Source-derived default health and ammunition values: catapult 600, ballista 200; cobble 65 direct damage / 2.5 explosion power; cluster 25 damage per stone / 12 stones / no explosion; fire pot 15 direct damage / 1.5 explosion power / 2-block ignition radius; explosive pot 10 direct damage / 3.5 explosion power; ballista bolt 20 damage.
- Persistent machine index, actor-state recovery, single-passenger mounting and ammunition loading within six blocks of the actual loaded carrier; unloaded saved records, incompatible weapons and full-health repair targets are excluded. Aim, partial draw, trigger, cooldown and shooting-angle changes now advance the saved revision. No-op aim or completed draws leave it unchanged. Concurrent multiplayer, item-debit crash conservation and new revision regression validation are pending.
- Source-timed trigger latch: catapult/ballista triggering remains active for up to 20 ticks after the rider dismounts, retaining the last valid operator as projectile owner. Both release weapons require a current or remembered driver before spawning (CatapultEntity.java:309–318, BallistaEntity.java:286–293). Invalid or unavailable player input/identity is treated as absent control. A never-operated machine cannot fire using the builder's identity; a legacy shooting catapult with no operator restores its loaded round. Persisting the last operator across reload and timing the latch relative to dismount rather than entity age remain local approximations.
- New siege actors (including each projectile/pellet) receive independent random version-4 UUIDs via the existing rand dependency. This removes the tick XOR counter alias shared by placement and projectile creation, including counter resets on restart. Existing saved actor IDs are unchanged; runtime uniqueness across restart awaits acceptance.
- Native transport-cart and small-horse-cart actors. Transport cart: one rider, 200 health, 15 km/h cap, vanilla vehicle acceleration/roll resistance/steering. Small horse cart: 250 health, one player plus one attached vanilla horse, 54-slot managed inventory, 22 km/h cap, source steering limits/rates, and horse-gated movement. Both persist actor state and use vanilla block-display assemblies.
- Sneak-use detaches an attached horse or opens the small-horse-cart inventory when no horse is attached; transport-cart sneak-use does not mount or open a menu. Horse selection uses the release's cart-body expansion by 3.5 blocks and excludes dead or occupied horses (SmallHorseCartEntity.java:209–283). The 54-slot stock chest view uses a single UUID-keyed saved archive of exact stack NBT, host-managed shared views and the release's less-than-eight-block access check (SmallHorseCartMenu.java:14–55). Unload/removal invalidates the old menu identity. New storage and interaction paths are static-only pending compile, multiplayer, restart and real-client checks.
- Ordinary cobble uses the launching catapult UUID as its causing entity; other ammunition uses the firing operator (CatapultEntity.java:309–349, BallistaEntity.java:295–300). Direct damage skips unresolved owners; the approximate explosion retains an owner when available. Launch-crew protection covers the operator and launcher; the builder no longer receives unconditional immunity. Old projectile payloads lacking a launcher UUID retain their operator attribution. Exact team friendly-fire and vanilla left-owner collision semantics remain blocked on the ABI.
- Repair kits package the upstream iron-nugget plus plank repair exchange: 5% of maximum health plus a 0–4 random bonus. Blast and direct projectile impacts damage nearby siege weapons.
- Siege table block, six-recipe native menu, atomic main-inventory debit, loaded-tick crafting and world output; six temporary crafting substitutes removed. Exact original client layout and crash-atomic output remain open.
- Stock-client block-display assemblies for both weapons and their projectiles; displays are recreated on actor load and cleared on unload/removal.

### Optional local audio

The default package contains only independently authored vanilla sound aliases.
Operators with permission from the relevant rights holders can stage the 23
release sound definitions and their 28 Ogg samples from the hash-pinned local
JAR. The script retains the native-only trebuchet alias and imports referenced
subtitle translations without including purchase certificates, Java code,
textures or unrelated resources. Do not commit the staged archive or redistribute
the resulting package without permission.

```powershell
python scripts/stage-siege-weapons-assets.py cache/siegeweapons-1.20.1-0.2.5.jar target/siege-weapons-audio.zip --authorized
scripts/pack-mod.ps1 -Crate siege-weapons -AssetPack target/siege-weapons-audio.zip -ReplaceSoundDefinitions assets/siegeweapons/sounds.json
```

The explicit replacement is required because the ordinary packer rejects
duplicate resource paths. Without that opt-in the default build is unchanged.
The staging tests use only synthetic audio fixtures. Authorized package loading
and audible client verification remain coordinator work.

## Known parity work remaining

- Ballista bolts now bounce on a team-protected target rather than passing through it (BallistaProjectile.java:106–139); catapult rounds continue without spending damage on that contact. The host team predicate is reused; exact vehicle-passenger team resolution and runtime verification remain open.

The reconciled queue branch passes strict Clippy and 41 unit tests. See
[PARITY.md](PARITY.md) for the release registration inventory, implemented
startup configuration, sound aliases and concrete queue dependencies. The two
revised automated scenarios still require the coordinator's integration run.
Statements below about pending compilation refer to the historical handoff;
they do not override this branch's successful unit checks.

- The upstream cart entities are registered in `ModEntityTypes` but no cart items are registered in upstream `ModItems`. This port adds independent cart items and placement. The small-horse-cart menu substitutes a stock 54-slot chest screen for the original GUI.
- The native port uses stock vanilla block-display assemblies for visuals, including catapult arm movement. Original 3D models, trajectory preview and client GUI are not included. Original audio is an authorized local packaging option only; the distributed defaults remain vanilla aliases.
- A dedicated cobblestone-shot item wraps the upstream vanilla cobblestone ammunition so the native item-use hook can load it onto a nearby catapult.
- Explosive block damage is a bounded hardness/radius approximation through the mod ABI's block-destroy operation, gated by the mob-griefing gamerule; submerged projectiles suppress blast and fire. Fire pots additionally light dry campfires, candles and candle cakes without altering their other properties, and search adjacent air for supported normal or soul fire (AbstractCatapultProjectile.java:313–350). Floor ignition checks actual dry replaceability rather than collision emptiness. The exact portal-lighting, additional replaceable tag, solid-render floor predicate, sound and game-event behavior remain approximations or unavailable through the present interfaces; this is not the exact vanilla explosion solver or upstream mob-explosion interaction. The repair kit is a crafted wrapper for the upstream iron-nugget-in-hand plus plank-in-inventory interaction.
- Rejected ballista damage now stops the current sweep and reverses velocity at 10% of incoming speed, with a bolt item drop below the release's squared-speed threshold (BallistaProjectile.java:106–139 and inherited arrow behavior). The reversed trajectory and previous pierce history are saved. Catapult contacts halve direct damage and blast power even when the damage call returns false (AbstractCatapultProjectile.java:206–240); the bounded, persisted per-target history prevents repeating a contact during a deferred sweep. Missing entity handles do not consume damage. Team-specific friendly-fire decisions and ballista knockback remain incomplete. Siege-machine collision uses release dimensions and the same ordered sweep as living targets; the launching machine is excluded by its persisted identity. Bounce and rejected-contact regressions are static-only pending compile and runtime validation.
- Vehicle durability and movement are persisted. Accepted native damage subtracts the original amount, with release-specific immunities and fire cadence. Lethal horse-cart damage drops exact archived stacks when entity drops are enabled; creative crouch discard and disabled entity drops erase the archive without spawning items. Failed live transfers retain the archive and roll back spawned entities, but separate player/chunk disk checkpoints and forced-crash conservation remain unverified. Exact environmental damage delivery and horse positioning/AI still need host support. The archive rejects writes above the host's 8 MiB saved-data limit.
- Package loading, multiplayer server play and restart validation are reserved for the coordinator. The source snapshot was adapted to the current SDK; no ABI offsets changed.
- Saved machines reject inconsistent ammunition phases, draw counters beyond a full redraw, and invalid cooldowns (CatapultEntity.java:101–127,154–168,306; BallistaEntity.java:86–116,283). Projectile state rejects damage/blast/fire values outside the ammunition profile and impossible embedded age. Legacy optional fields and undrawn placements remain accepted. Corruption and per-tick restart fixtures await execution; this is validation of individual records, not cross-save transaction recovery.
- Launch checks both live spent-state writes before attempting individual native actor spawns. When every spawn is rejected, the weapon restores the same loaded ammunition at a newer revision; a partially accepted 12-pellet cluster remains spent, without retrying rejected pellets. The release ignores the entity-add return (CatapultEntity.java:334–350, BallistaEntity.java:295–300); this is a local conservation policy for explicit host rejection. Separate index, actor and projectile saves are still not atomic, and failed restoration writes or crashes between them remain outside this guarantee. Regression and fault-injection acceptance are pending execution.
