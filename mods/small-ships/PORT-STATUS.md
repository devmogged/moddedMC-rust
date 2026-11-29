# Small Ships 2.0.2 (Fabric 1.20.1)

Issue: https://github.com/devmogged/moddedMC-rust/issues/198

Behavior reference: Modrinth release EVC4lV4p; upstream 1.20.1 branch
commit 628cb82ee0273a902409b80054d02392529272b1 (version 2.0.2).
The release is ARR. This implementation contains independent Rust logic and
uses stock Minecraft item models and block displays, not upstream code or assets.

## Initial vertical slice

* Register ship kits for seven hull families and eleven released wood variants.
* Source default hull health, speed/turn conversions, acceleration, oar fractions,
  sail-stage delay, seat counts, and cannon capacities.
* Water-directed kit placement with loaded-cell checks and consumption only on
  successful native actor creation. Hull state persists on the actor.
* Stock-client boarding, first passenger as helm, jump edge or helm interaction
  to toggle sail, forward/back to adjust propulsion, left/right to steer.
* Cannon installation using the held cannon while at the helm; a held solid ball
  fires a controlled projectile. Installed count and reload deadline persist.
  Swept living impacts use the source default living damage (37.5), muzzle
  speed (2.6), drag (0.99), gravity (0.06), and reload time (75 ticks).
* Four stock block displays reconstruct the hull after load.

## Remaining parity

This is a starter slice, not a full port. Live scenarios must be run by the
coordinator. Existing actor carriers cannot use the registered-mob custom seat
offset API; it also supports only 16 offsets while some hulls have more seats.
The projectile sweep only targets living entities, preventing native actor hull
damage. There are no companion models or custom key bindings yet. Hull dimensions
and sampled collision are approximations, water-only placement omits vanilla
land launch and full buoyancy; wind, biome/cargo/cannon speed penalties, automatic
mob boarding, fixed seats, seat switching, cargo menus, individual cannon stations,
fuse timing, additional ammo types, explosions, sails/hull damage and repair,
leashing, ship upgrades, dockyard, recipes, loot, sounds and animations remain.
The hull health field is persisted but does not yet implement a damage system.

No ABI fields or engine changes in this slice.
