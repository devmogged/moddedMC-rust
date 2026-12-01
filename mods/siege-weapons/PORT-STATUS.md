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
- Rider-driven forward/reverse movement with collision-aware native entity movement. Source acceleration (0.01/tick), roll resistance (0.005/tick), coasting and speed caps (catapult 10 km/h, ballista 7 km/h) replace fixed per-input steps; speed is saved and launch positions use the actual post-movement carrier location (AbstractVehicleEntity.java:180–214, CatapultEntity.java:258–260, BallistaEntity.java:239–241). Mounted A/D adjusts catapult range, substituting for the release's scroll-wheel packet without dismounting the rider. Look-based aiming remains a stock-client substitution.
- Catapult draw/load/fire state machine, adjustable 0–100 launch range, and ballista's 100-tick redraw cycle. Both items deploy already drawn with placement yaw offset by 90 degrees, as in the release.
- Cobblestone, 12-stone cluster, fire-pot, explosive-pot and ballista-bolt ammunition.
- Projectile movement with 0.99 drag, 0.06 downward acceleration per tick for catapult ammunition, swept block-shape and entity AABB collision ordered by first intersection, owner exclusion, damage decay on piercing and bounded lifetime. Unavailable chunk collision data defers the step without deleting the projectile. Ballista bolts use arrow gravity and water drag, speed-scaled critical damage, and persistent embedded state with pickup and dislodging.
- Source-derived default health and ammunition values: catapult 600, ballista 200; cobble 65 direct damage / 2.5 explosion power; cluster 25 damage per stone / 12 stones / no explosion; fire pot 15 direct damage / 1.5 explosion power / 2-block ignition radius; explosive pot 10 direct damage / 3.5 explosion power; ballista bolt 20 damage.
- Persistent machine index, actor-state recovery, single-passenger mounting and ammunition loading within six blocks; aim, partial draw, trigger, cooldown and shooting-angle changes now advance the saved revision. No-op aim or completed draws leave it unchanged. Concurrent multiplayer and new revision regression validation are pending.
- Source-timed trigger latch: catapult/ballista triggering remains active for up to 20 ticks after the rider dismounts, retaining the last operator as projectile owner.
- Native transport-cart and small-horse-cart actors. Transport cart: one rider, 200 health, 15 km/h cap, vanilla vehicle acceleration/roll resistance/steering. Small horse cart: 250 health, one player plus one attached vanilla horse, 54-slot managed inventory, 22 km/h cap, source steering limits/rates, and horse-gated movement. Both persist actor state and use vanilla block-display assemblies.
- Sneak-use detaches an attached horse or opens the small-horse-cart inventory when no horse is attached; transport-cart sneak-use does not mount or open a menu. Horse selection uses the release's cart-body expansion by 3.5 blocks and excludes dead or occupied horses (SmallHorseCartEntity.java:209–283). The 54-slot stock chest view uses a single UUID-keyed saved archive of exact stack NBT, host-managed shared views and the release's less-than-eight-block access check (SmallHorseCartMenu.java:14–55). Unload/removal invalidates the old menu identity. New storage and interaction paths are static-only pending compile, multiplayer, restart and real-client checks.
- Projectile friendly-fire protection covers the weapon owner and the firing operator as the local crew. The ABI exposes team names and alliances, but not the team's friendly-fire setting.
- Repair kits package the upstream iron-nugget plus plank repair exchange: 5% of maximum health plus a 0–4 random bonus. Blast and direct projectile impacts damage nearby siege weapons.
- Siege table block, item registrations and independently authored crafting recipes; weapon production currently uses ordinary crafting instead of the original timed siege-table interface.
- Stock-client block-display assemblies for both weapons and their projectiles; displays are recreated on actor load and cleared on unload/removal.

## Known parity work remaining

- The upstream cart entities are registered in `ModEntityTypes` but no cart items are registered in upstream `ModItems`. This port adds independent cart items and placement. The small-horse-cart menu substitutes a stock 54-slot chest screen for the original GUI.
- The native port uses stock vanilla block-display assemblies for visuals, including catapult arm movement. Original 3D models, sounds, trajectory preview and client GUI are not included.
- A dedicated cobblestone-shot item wraps the upstream vanilla cobblestone ammunition so the native item-use hook can load it onto a nearby catapult.
- Explosive block damage is a bounded hardness/radius approximation through the mod ABI's block-destroy operation, gated by the mob-griefing gamerule; submerged projectiles suppress blast and fire. It is not the exact vanilla explosion solver or upstream mob-explosion interaction. The repair kit is a crafted wrapper for the upstream iron-nugget-in-hand plus plank-in-inventory interaction.
- Rejected ballista damage now stops the current sweep and reverses velocity at 10% of incoming speed, with a bolt item drop below the release's squared-speed threshold (BallistaProjectile.java:106–139 and inherited arrow behavior). The reversed trajectory and previous pierce history are saved. Team-specific friendly-fire decisions and ballista knockback remain incomplete. Siege-machine collision uses release dimensions and the same ordered sweep as living targets; the launching machine is excluded by its persisted identity. New bounce regression is static-only pending compile and runtime validation.
- Vehicle durability values and movement are persisted, but generic attacks on native carts and exact horse positioning/AI control still need host support. Cart destruction does not yet drop inventory: the saved archive is retained on removal, rather than deleting items or risking duplicate drops without an atomic archive-to-world transfer. Removed-cart contents are therefore inaccessible through normal gameplay. The saved-data menu commit couples archive updates to accepted clicks, but separate player/chunk disk checkpoints and forced-crash conservation remain unverified. The archive rejects writes above the host's 8 MiB saved-data limit.
- Package loading, multiplayer server play and restart validation are reserved for the coordinator. The source snapshot was adapted to the current SDK; no ABI offsets changed.
