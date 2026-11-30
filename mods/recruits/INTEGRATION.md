# Recruits 1.15.2 native port — integration handoff

Upstream reference:
`cache/recruits-upstream`, branch `origin/1.21.1`, commit
`d9df864d927ea1795fa8cb02dcf04aef4188ceb5`, `gradle.properties mod_version=1.15.2`.
Exact release-JAR source mapping has not been established. No licensed Java
source or art is redistributed.

The source module contains:

- `src/model.rs`: all 12 active upstream entity IDs; six worksite IDs;
  source default emerald hire prices; versioned binary record (`RC\x03`,
  85-byte base + bounded original villager NBT + six length-prefixed equipment
  slots). Version-2 records remain readable. Owner/group, movement/combat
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
  sight and ballistic attacks for equipped Bowman/Crossbowman/Nomad at the
  current compatibility ranges (15/13/13 blocks), and equipment-derived armor
  attributes.
- `src/ranged.rs`: controlled arrow entities, source launch speeds and base
  elevation, gravity, drag, swept block/entity collision, friendly interception,
  shooter-attributed arrow damage and kill credit. Crossbows use an 80-tick
  firing interval. Default unlimited ammo matches upstream; configurable
  ammunition, exact damage/spread, charge stages, recovery and wear are pending.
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
   rendering, item durability/shield blocking and the source's 15-slot recruit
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

Keep the module's Rust source and fixtures independent from unrelated
workers; do not edit shared host code from this scope. Report exact Cargo
error outputs to prime rather than assuming absent gates are code failures.
