# Steam 'n' Rails

This port follows Forge 1.7.3 for Minecraft 1.20.1, built from release revision
`e5947616ee54cabea325ea61ce2e9be107f61225`. The Rust mod uses Create's
standard track placement and railway graph through `create:tracks` v1.
[Released JAR](https://modrinth.com/version/7Uk6lWkU) ? [Release source](https://github.com/Layers-of-Railways/Railway/tree/e5947616ee54cabea325ea61ce2e9be107f61225)

Build with `scripts\pack-mod.ps1 -Crate railways -Dependencies create` and
install alongside `create.mmc`. Supply the released JAR locally through
`MODDEDMC_ASSET_JARS` for the oak track models.

Ordinary standard-gauge tracks can share a route with Create andesite track.
Apply two nuggets with a Deployer, then finish the selected sleeper with a
Mechanical Press. Crimson, warped and blackstone tracks use gold nuggets.
The other ordinary materials use iron or zinc. Bamboo track starts with a
piece of bamboo, and stripped bamboo track starts with a bamboo slab.

### Track switches

Bind an andesite or brass switch to a track before placing it beside the
rail. Normal and sneak use select the available routes; projectile hits and
redstone cycle or select routes, and a powered lock prevents changes. Brass
switches also support manual and automatic train routing through the wrench
setting. The selected exit and mode survive reload, and the route falls back
when its branch is removed.

The animated switch flags, handles, route indicators and goggles show the
resolved graph state through `create:switch_views` v1. Indicators account for
signal overlap, track slope and casing; on Phantom Track they use the same
effective held-item reveal tag as the track. The full sloped and curved track
casing mesh is a separate remaining port item tracked in #2224.

### Train couplers

Bind a Train Coupler to the first track and place it alongside the rails. Set
the distance to the second targeting point with the wrench's Edge spacing
board (3–15 blocks). Wrench the side outside the board to cycle Both,
Coupling and Decoupling. A redstone rising edge performs the allowed operation
only when the appropriate carriage ends align; holding the signal cannot
repeat it. Goggles and the comparator report which ends are occupied and the
available operation.

Coupling appends the rear carriages to the front train. A rear schedule is
adopted if the front has no schedule or has completed it; otherwise the rear
schedule is dropped. When both trains have schedules and the front one has
completed, that front schedule is dropped. Decoupling keeps the schedule on
the carriage that held it, including after saving and reloading the world.

### Train fuel and realism

Liquid fuel tanks and portable fuel interfaces supply the assembled train's
burn counter. Create also burns one solid furnace fuel item at a time from
eligible mounted cargo, in carriage travel order, even without Railways. The
liquid-fuel pass runs before the solid-fuel scan. Non-fuel cargo is untouched;
empty buckets return to the fuel inventory, and item vaults and internal
dispensers are excluded. Set
`realisticTrains = true` under `[realism]` in `config/railways-server.toml` to
enable the released empty-fuel speed and acceleration reduction; the default
is false. The train's remaining fuel and cargo persist on restart. The
[solid-fuel scenario](../../tests/scenarios/railways-train-solid-fuel.txt)
exercises this configuration with a mounted barrel and vault. The
[client scenario](../../tests/client/railways-train-solid-fuel.txt) checks
player driving and the returned barrel contents after reload.

Ordinary train relocation uses a wrench on a stationary carriage, followed by
a click on the destination track. The server checks the full wheel path before
committing the new positions. Set the top-level `unlimitedCreativeRelocation = true`
in `config/railways-server.toml` to waive the source distance limit in Creative;
the default is false and Survival retains its normal range. Railways also tries
to park a relocated non-handcar train at an available station within 1.25 blocks.

### Wireless conductor train controls

Equip a conductor with a Redstone Link and copy the six frequencies from a
configured Linked Controller. Seat the conductor beside correctly facing Train
Controls before assembly. The forward and backward frequencies cancel by signal
strength; two opposing cabs allow full-speed travel in either direction. Left
and right steer relative to the selected cab, Jump brakes at an approaching
station, and Sneak sounds an assembled Steam Whistle. An active schedule or a
mounted player takes priority. Removing wireless input or dismounting releases
the control lease without ejecting the conductor from its seat.

The seat and copied frequencies persist across a world reload. For now, equip
or remove the job while the conductor is standing: the generic mounted-mob
inventory transaction is tracked separately in #3079.
