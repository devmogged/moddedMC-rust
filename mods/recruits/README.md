# Recruits — native server module

Native port in progress of **Recruits 1.15.2**, pinned to its Minecraft Java
1.21.1 source, for the stock-client Minecraft Java 26.3 RustCraft server.
All visuals use existing vanilla villager/fletching-table carriers. The
original NeoForge mod requires a modded client for distinct unit models,
menus, banners and projectile animations; this implementation intentionally
uses stock-client inputs while its compatible host APIs are developed.

The crate registers **12 source entity IDs**: recruit, recruit_shieldman,
bowman, crossbowman, horseman, nomad, messenger, scout, patrol_leader, captain,
villager_noble and siege_engineer. Each entity has native configured health,
movement speed, melee damage, owner, group, order and aggression. The six
profession worksite blocks are recruit_block, recruit_shield_block,
bowman_block, crossbowman_block, horseman_block and nomad_block.

## Natural patrols

By default, recruit patrols have a 15% chance to spawn every 30 minutes per
dimension with the vanilla `spawn_patrols` gamerule enabled. Their size and
composition vary from tiny infantry groups to large mixed armies; caravan
rolls currently spawn the guard escort. A commander leads each group around
random loaded, dry waypoints. Units can be hired individually, leaving the
patrol and cancelling their despawn timer. Unhired patrol units become
eligible for random despawning after 45 loaded minutes away from players.

Set `ShouldRecruitPatrolsSpawn`, `RecruitPatrolsSpawnChance`,
`RecruitPatrolSpawnInterval` and `RecruitPatrolDespawnTime` in
`server.json` to customize these rules.

The optional pillager patrol spawner is disabled by default. Enable
`ShouldPillagerPatrolsSpawn` and configure `PillagerPatrolsSpawnChance`
(25%) and `PillagerPatrolSpawnInterval` (45 minutes). It creates weighted
groups of pillagers, witches and vindicators in the overworld, warns the
selected player with a raid horn, and sends the group toward their position.
Native raid leadership and continued patrol navigation need host support.
Set `PillagerFriendlyFire` to false to cancel native illager projectile
impacts against their allies. The upstream default is true.

By default `AllowArrowCleaning` removes native arrows and tridents which
cannot be picked up and have been grounded for over 300 ticks. The loaded
world is checked every 100 ticks; set the option to false to disable it.

`NoDamageImmunity` (default false) disables the ordinary living-entity
hurt cooldown globally. `AcceptedDamagesourceImmunity` retains it for
the configured native damage message IDs, defaulting to environmental
damage such as fire, lava and drowning.

Operators (level 2) can explicitly spawn patrols at their location with
`/recruits spawn recruitPatrol <tiny|small|medium|large|huge|caravan>`
or `/recruits spawn pillagerPatrol <tiny|small|medium|large>`.

Unhired recruit patrols can engage hostile monsters; faction diplomacy
applies to owned recruits after hiring.

## Survival play

Place a worksite and hold emeralds while right-clicking it with a loaded,
adult, unmounted vanilla villager standing within four blocks. The worksite
consumes the class-specific hire payment, converts that villager into an owned
recruit, and preserves its original full NBT snapshot in the recruit's
persistent state for future dismissal. Empty or underfunded clicks explain
what to do in the action bar. Native recruits spawned through commands can
also be hired through direct interaction, except non-hireable nobles. Source default hiring fees are:

| Class | Emeralds |
| --- | ---: |
| Recruit | 4 |
| Bowman | 6 |
| Crossbowman | 8 |
| Shieldman | 10 |
| Nomad | 19 |
| Horseman | 20 |
| Messenger | 32 |
| Scout | 32 |
| Siege Engineer | 48 |

The three companion fees use the source noble hire-trade prices for
direct hiring as a compatibility fallback. Nobles are not hireable.
Assassin and Assassin Leader are commented out in the pinned release's
entity registry; the native port does not activate these unfinished classes.

Owned Scouts can start or stop one-minute scouting reports with
`/recruits scout <recruit> start` and `/recruits scout <recruit> stop`.
Neutral scouts report enemy factions; Aggressive and Raid scouts also report
neutral targets, subject to faction and treaty protections. Reports include
visible loaded players and troops with their faction, direction and
distance. Scouts scan a 200-block search box and use native sight, which
is limited to 128 blocks. Passive scouts do not report targets.

Use `/recruits messenger <recruit> send <player> "message"` to deliver a
private chat message to another player in the current dimension. Sneak-click
an idle owned messenger with an item to exchange its main-hand parcel (up to
512 serialized bytes). The recipient right-clicks the messenger to acknowledge
and receive the parcel. Faction leaders can send a treaty with
`/recruits messenger <recruit> treaty <player> <hours>`; the other leader
right-clicks to accept or sneak-right-clicks to reject.
`/recruits messenger <recruit> cancel` recalls the messenger.
Dispatch and recall require the owner within 64 blocks. Missions persist on reload.
On arrival, the messenger sounds the second vanilla goat-horn variant once.
Messenger travel uses safe loaded landing positions and ordinary navigation.
A mounted messenger moves its horse and preserves the current seats during
the hop. Messenger missions use local recipients and loaded landing positions.
Custom messenger screens remain pending.

Nobles offer one of the four source trade specializations. Right-click
the noble or run `/recruits noble <noble>` to list the unlocked offers,
prices, and remaining stock. Run
`/recruits noble <noble> select <class>` (for example `scout`), then
right-click that same noble with the quoted currency payment within 60 seconds.
Append a banner color to select an owner-scoped group (for example
`select scout red`). By default at least three eligible adult villagers must
be loaded within 32 blocks; the nearest is converted using the same
preserved-villager transaction as worksite hiring. Set
`NobleVillagerNeedsVillagers` to false in server.json to spawn the recruit
at the buyer instead. Nobles enforce their faction's trade embargo.
Trades add 15 progress, recruit XP levels add 20, and companions hired here
gain four XP levels. Trades unlock new classes at levels 2–3
and restock one use every ten loaded minutes. Sleeping in a nearby free bed
at night restores 1–3 uses per offer after a one-minute cooldown. Regular
restocks start that cooldown, and sleeping leaves the ten-minute restock
schedule in place. Trade specialization, stock, level and both countdowns
persist on restart.

Horsemen and Nomads use native saddled mounts and mounted movement and
attack goals, with infantry/ranged fallback behavior while unmounted. Nomads
are mounted archers in the pinned source, with no separate camp-building goal.

Village conversion runs near loaded players. By default, an adult unemployed
villager can become a noble after about 60–90 seconds when at least seven
villagers and no existing noble are within 100 blocks. Its custom name and
original inventory snapshot are preserved. Naturally spawned iron golems
can instead become village defenders (or be removed when the nearby recruit
count reaches `MaxSpawnRecruitsInVillage`, default 1); player-built golems are excluded. Defenders
stay near their spawn, attack monsters and players with sufficiently negative
nearby villager gossip reputation, and become ordinary recruits if hired.
Disable these mechanisms separately with `NobleVillagerSpawns` and
`OverrideIronGolemSpawn` in server.json. Noble conversion inherits the
villager's native home and meeting point when present; custom profession
assignment remains unavailable. Siege Engineers use owned catapults and
ballistas when the Siege Weapons mod and its native controller are loaded.

Set `RecruitCurrency` in `server.json` to a registered item ID such as
`minecraft:diamond` and restart to change the item accepted for hiring.
Unknown items fall back to emeralds.

The six source `*StartEquipments` configuration keys accept lists of
equipment sets (main hand, offhand, feet, legs, chest, head). Empty slots
are represented by empty strings; unknown item IDs are skipped. Nobles
share the Shieldman configuration. The server rolls a set for each new
recruit, even when several spawn in the same spot. `MountWhitelist` replaces the source
default mount list; the legacy boat ID also matches current wood-specific
boats and rafts.

The six tables have stock-client fallback shaped crafting recipes in
`resources/data/recruits/recipe/`. The pinned source sells these tables
through custom villager merchant trades (8, 10, 15, 20, 30, 30 emeralds,
respectively). Native villager worksite trades are registered when
`ShouldProfessionBlocksTrade` is enabled.

Right-click an owned recruit with an empty hand to cycle **Follow → Hold
Here → Wander**. Sneak-click to cycle **Neutral → Aggressive → Raid →
Passive**. Other stock-client shortcuts:

| Held item | Behavior |
| --- | --- |
| Compass | Return toward the soldier's recorded position |
| Map | Move the anchor to the commander's position; hold there |
| Color banner | Assign soldier to its commander's corresponding banner group |
| Goat horn | Order nearby same-group soldiers to follow |
| Bell | Order nearby same-group soldiers to hold |
| Sneak + bell | Dismiss this soldier, restoring its original villager and saved inventory |
| Bread or cooked beef | Feed the soldier and heal up to four health points |
| Sneak + food | Fill the soldier's eight-slot food reserve for automatic eating (except messenger parcels) |
| Emerald | Restore morale when periodic payment is disabled |
| Sneak + configured recruitment currency | Prepay wages when periodic payment is enabled |

Only the saved owning player can change an already hired recruit. Soldiers
follow owner positions through loaded UUID lookup using the source's squared
distance thresholds (9 to start, 7 to stop) and movement multiplier (1.05).
Protect moves at speed 1.15 when farther than ten blocks from the owner,
using deterministic formation offsets as a compatibility approximation.
Soldiers respond to threats and protect allies, retain commands on restart,
run native navigation and melee attacks against hostile mobs, and never
choose neutral villagers or players as targets. Melee swings use the
equipped weapon's effective damage and attack speed, including custom
item modifiers for the main hand.
Melee combat starts within 32 blocks for ordinary soldiers and within five
blocks for bowmen, crossbowmen and nomads; existing target retention is separate.
New infantry, shieldmen and horsemen can spawn with either of their upstream
default weapons; shieldmen and horsemen retain their starting shields.
Ordinary piglins are recognized as monsters even in Neutral aggression,
matching the source's `Enemy` classification (`AbstractRecruitEntity.java:1935–1950`).
The upstream target blacklist
also excludes creepers and ghasts by default; replace it with a
`TargetBlackList` array in `server.json` and restart to customize it.
Idle soldiers search for enemies once every 20 server ticks, staggered by
entity ID to spread the cost across large armies.
Soldiers already fighting reconsider nearby enemies every 60 ticks.
Dead, removed or otherwise invalid combat targets are cleared immediately,
without waiting for the next search.
Bowman, Crossbowman and Nomad
launch **controlled ballistic arrow entities** with gravity, drag, swept
collision and shooter-attributed damage. Terrain or a friendly entity stops
the arrow; unloaded terrain ends the flight without damage. Bowmen and
crossbowmen following an owner more than ten blocks away continue following
while shooting (RecruitRangedCrossbowAttackGoal.java:275–282).
Wandering crossbowmen fire at distant targets without advancing toward them.
Needs/morale advance in loaded-time
intervals; starving soldiers take no starvation damage by default. Set
`RecruitsStarving` to `true` in `server.json` to enable 0.25 native
starvation damage each loaded hunger interval at exactly zero hunger.
Set `RecruitsUpdateHungerAndMorale` to `false` in the mod's `server.json`
and restart to disable periodic hunger and morale updates. Combat and direct
feeding still change needs.
Periodic wages are disabled by default. Set `RecruitsPayment` to true,
`RecruitsPaymentInterval` (minutes, default 15), `RecruitsPaymentAmount`
(default 1) and `RecruitsNoPaymentAction` (default `MORALE_LOSS`) in
`server.json`. Both numeric settings allow 1–1453. Sneak-right-click an
owned recruit with plain `RecruitCurrency` to deposit prepaid wages.
Unpaid soldiers lose 30% of morale, are dismissed, or despawn according to
the setting. `DISBAND_KEEP_TEAM` releases ownership and group membership while
preserving the former faction ID and recruit inventory across reloads. Owned
recruits resolve their current owner's faction; rehiring clears the retained ID.
Retained factions participate in recruit diplomacy and friendly-fire protection,
but ownerless attacks on players remain unavailable through the host PvP policy.
Reserved food survives reload and is consumed
at the source hunger/injury thresholds. Effective item-use container remainders
are retained in the recruit's reserve (including stack components); eating is
deferred if no room remains. The eating animation and native consume effects
remain unavailable. Chest/entity resupply remains unavailable.
Use `/recruits inventory <recruit>` within eight blocks of an owned, unmounted
recruit to edit its six gear slots and nine reserve slots in a vanilla
inventory menu. The older plain-arrow counter is shown separately.

Sneak-right-click an owned recruit with compatible equipment while its
matching slot is occupied to store one spare. Normal right-click replaces
the equipment as before. Spares and food share nine reserve slots (at most
eight food stacks, merged by item and components up to the native stack limit). A broken weapon, armor piece or shield selects a
compatible spare using vanilla weapon/armor values and wear; spare stacks
survive reload and drop with the inventory.
Set `RecruitsMaxXpLevel` in `server.json` and restart to change the
maximum recruit XP level (default 20, allowed range 10–1453).
Actual level advances play the vanilla level-up and villager celebration sounds;
repeated XP thresholds at the cap do not play them.
Permitted player kills grant 50 XP and ten morale, including the base kill
reward. Breaking mod-owned weapons and armor plays the vanilla item-break sound.
New recruits start at 50 hunger and 50 morale; hiring or rehiring preserves
their existing hunger and morale. Loaded unhired recruits also lose hunger
and recover morale when healthy or saturated, without ownership-based morale
penalties.

The native `/recruits` army orders control your **loaded** nearby units within
100 blocks of the player's bounding box, with ownership checked independently
on each unit. Use
`/recruits status` for a class breakdown, `/recruits follow`, `hold`,
`return`, `wander`, `protect` or `work` for squad orders and `/recruits
neutral`, `aggressive`, `raid` or `passive` for aggression. To select a
specific colored banner group, use `/recruits group red follow` (or any
other vanilla banner color plus an order). Commands deliberately do not
alter other players' units. Distant or unloaded armies need the host's
cross-dimensional ownership ledger and cannot be addressed this way yet.
Use `/recruits group red ungroup` to remove nearby owned recruits from that
banner group without dismissing them or changing their orders.
Create and edit personal routes with `/recruits route create <name>`,
`add <name> <x> <y> <z> <wait-seconds>`, `edit <name> <index> <x> <y> <z> <wait-seconds>`,
`remove <name> <index>`, `rename <name> <new-name>` and `delete <name>`.
Use `list` or `show <name>` under the same command to inspect saved routes.
Waypoint indices start at one. Routes are saved server-side per world and owner;
each route supports up to 512 ordered points.
Copy a route to an online player with `/recruits route transfer <name> <player>`;
the recipient's existing route of that name is never replaced. To move a route
between worlds, create an empty destination route, then use `export <name> <index>`
to obtain an import command for up to three waypoints. Run those import commands
in order (indices 1, 4, 7, ...); they append only at the current end of the route.
Use `/recruits route assign <name> <recruit>` to start an owned patrol leader
within 64 blocks on a snapshot of that route. It starts at the nearest
waypoint, waits at each point for the configured time and loops. The
current point and wait survive reload. `/recruits route clear <recruit>`
stops the patrol and holds its current position. Other movement orders
cancel the assignment; edits to a saved route require assigning it again.
Below 25% health the leader retreats along its route to the first waypoint,
avoids combat, and waits there until healed or given another order.
Use `/recruits group red assign` to assign all nearby owned recruits to the
red group, including recruits already in another banner group.
Named groups are also supported: `/recruits groups create <name>`,
`groups rename <name> <new-name>`, `groups list`, and
`groups assign <name> <recruit>` (one nearby owned recruit).
Use the name in existing `/recruits group <name> <order>` commands, including
formation orders. `groups split <name> <new-name>` moves alternating
recorded members to a new group, including members in unloaded chunks; `groups merge <source> <destination>`
retains the destination and redirects old group IDs, including unloaded
members. Banner names remain reserved for their original shortcuts.
Use `/recruits group red disband` to dismiss the owned members of that
group. Standalone recruits become available for rehiring; worksite conscripts
restore their original villagers, as with individual dismissal.
Use `disband-keep-team` instead to retain the current Recruits faction
on released units. The saved roster queues orders for recorded members
in the same dimension and checks their ownership again when they load.
Use `/recruits transfer <recruit> <recipient>` to transfer one owned recruit
within 64 blocks to another online player in the same dimension. The recruit
leaves its old group and follows the recipient, retaining its experience,
equipment and original villager snapshot.
Entering Raid aggression cancels the current movement order and resumes
wandering, preserving the saved hold position.

Use `/recruits formation-tight line` or `/recruits group red formation-tight line`
to assemble a formation at half the normal spacing; all named layouts support
this variant.

Use `/recruits formation-follow <layout>` (or `formation-follow-tight`) to
assign persistent slots relative to your position and facing. Group selection
works the same way as for stationary formations; issue a normal movement
order to release the slots.

Use `formation-hold` to center on your recruits, `formation-face` to
rotate around the last stationary center, `formation-forward` or
`formation-backward` to shift it, and `formation-move` to set it from
your look direction. Pass the layout name as the final argument. Add
`-tight` for half spacing or use the commands under a named group.

`/recruits protect-entity <target>` and its group variant protect a loaded
living entity instead of the commander. `/recruits mount <recruit> <target>`
orders one owned recruit to approach an eligible nearby vanilla mount for
up to ten seconds. `/recruits dismount` (also available per group) cancels
pending mount orders and dismounts selected riders. `/recruits remount` and
its group variant reuse the last mount UUID, including after a reload, if
the mount is still loaded and eligible. Normal movement orders replace the
active entity-targeted order without forgetting the mount. A deliberate
dismount prevents incidental riding for nine seconds, unless an explicit
mount order is accepted first.
Native horses, including skeleton and zombie horses, are eligible independently
of the mount whitelist. Siege engineers and captains may also use their
respective supported vehicles, subject to the native ownership and seat checks.

`/recruits strategic-fire` orders nearby owned bowmen and nomads holding
bows to hold and fire high-arcing volleys at the block you are looking at
(within 200 blocks). The group variant selects only that group.
`strategic-fire-off` or a new movement order cancels the volley.
Normal combat takes priority for archers. Ammunition and bow durability are
consumed through the existing ranged combat implementation. Siege engineers
mounted on their commander's catapult or ballista can aim and fire a loaded
round with the same order when Siege Weapons is installed.

## Factions, diplomacy and treaties

Use the stock server command `/recruits-faction` in place of the Java mod's
faction screens and packets:

- `create <id>`, `join <id>`, `invite <player>`, `leave`,
  `kick <member>`, `promote <member>`, `list`, `status`.
  Join requests and invitations require consent from both sides; a leader
  leaving disbands the faction. Leaders can promote another member first.
- `rename <name>`, `unit-color <0-15>`, `team-color <0-15>`,
  `banner` (hold a banner), `friendly-fire <true|false>` (when server
  override is disabled). Faction display names, team colors, player membership
  and friendly-fire settings are synchronized to native scoreboard teams;
  unit colors and banners remain stored faction metadata.
- `relation <id> <ally|neutral|enemy>`, `diplomacy`,
  `treaty-offer <id> <hours>`, `treaty-accept <id>`, `treaty-reject <id>`.
  Relations are directional; accepted treaties reset both directions to
  neutral and prevent combat in both directions until real-time expiry.
- Use `embargo <player>` and `unembargo <player>` to manage trade access
  to the faction's nobles and vanilla villagers on its scoreboard team.

Faction creation costs 10 recruitment currency by default and a faction
holds at most five players (including the leader). Set
`FactionCreationCost`, `MaxPlayersInFaction` (0 means unlimited),
`ShouldFactionManagingBeAllowed`, `ShouldFactionEditingBeAllowed`,
`GlobalTeamSetting` and `GlobalTeamFriendlyFireSetting` in the mod's
configuration. NPC caps are enforced by `MaxNPCsInFaction`,
`MaxRecruitsForPlayer` and `unit-limit <number>`. The save-global ownership
ledger retains recruits across chunk unloading. Existing saves register their
previously owned recruits as those entities load; operators can correct the
stored counts via `/recruits admin unitsManager` and `factionManager`.

On startup, Recruits also applies the global friendly-fire and friendly-invisibility
settings to all existing native scoreboard teams, as in the Java release.
With the global override disabled, individual Recruits factions can set friendly fire.

The faction ID is the native team name; creation rejects an existing native
team of the same name. Saved players are reconciled after membership changes
and periodically, including offline members and profile-name updates on login.
Attributed hits on players honor the recruit's assigned protection target.
A significant hit from a dismissed recruit that kept its faction uses that
faction for the same treaty and war rules as an owned unit.

Loaded recruits join their owner's current faction (or their retained faction
after a keep-team dismissal) by UUID. Unloaded recruits reconcile when they
next tick. Disbanding removes the native team; normal scoreboard saves persist
its members across restarts.

Owned recruits respect same-owner/group protection, allied factions, friendly
fire settings and treaties. Neutral recruits seek enemy factions or defend
their owner; Aggressive and Raid can also seek neutral owned recruits and
players. Passive recruits never seek targets. Creative and spectator players
are excluded. Player targets also require host PvP/team permission and a
loaded owner in the same world. A significant
allowed hit on a recruit (projected health below 75%) declares mutual war.
The attributed player damage hook applies these faction protections to
player victims, including projectiles with a known shooter. An allowed hit
between factions can declare mutual war when projected health falls below 75%.

## Implementation boundaries

### Territory claims

In the Overworld, use `/recruitsclaim create <name>` to claim a 5-by-5
chunk area around your current chunk. The default price is 64 of the configured
hiring currency; `extend <id>` adds the adjacent chunk you stand in for 15.
Creative players do not pay. Use `list`, `inspect` (current chunk), `remove <id>`
(exposed current chunk), `abandon <id>`, `rename <id> <name>`, or
`flags <id> <interaction> <placement> <breaking>` (each flag is 0 or 1).
Operators can use `/recruitsclaimadmin mark <id> <0|1>` or
`health <id> <amount>`, and creative operators can use
`/recruitsclaimadmin delete <id>`. New faction claims require the faction
leader to create them. The faction leader and current claim owner may
manage them; `transfer <id> <player>` transfers ownership to an online
faction member outside a siege.

Claims and inventory purchases share the host's durable archive transaction.
New faction claims follow current Recruits membership and diplomacy.
Legacy and unaffiliated claims retain their scoreboard/personal fallback.
Disbanding a faction removes its faction claims on the next maintenance pass.
Claim protection covers
final player placement and destruction of vanilla and native blocks, including
the creative operator bypass, and supported right-click targets. When
`ExplosionBreaksBlocksInClaims` is enabled, affected positions inside claims
are removed from native explosion block effects and fire, including blasts
originating outside the claim. Entity damage and knockback still occur.
Bucket use on a resolved block hit also requires claim membership. The native
final-placement hook covers non-player sources; creative operators bypass the
right-click checks. Containers exposed through the native container interface
are included. Secondary block mutations and full explosion cancellation remain
unavailable.
Every 15 seconds, loaded hostile faction units can initiate a siege; every
five seconds an ongoing siege loses three health while the configured
threshold is met. A qualifying main attacker keeps precedence over a larger
late arrival. At zero health the claim passes to that faction's leader.
Dropping below the threshold resets health. Admin claims are immune, and
the optional online-owner gate checks players across dimensions. Unloaded
claims pause and partially loaded claims count only available entities.
Do not rely on claims as a complete anti-grief system. Conquest assigns native
villagers and unowned nobles to the winning faction and drives villager alarms.
The companion route map displays sampled claim regions. Optional Java-addon
siege events remain unavailable.

Recruits with an offhand shield can raise it against a threatening mob
targeting them. Pumpkin handles facing, block delay, damage reduction and
shield disable. Recruits applies the source's extra pre-hit wear and keeps
the worn shield in its persistent inventory. Use `/recruits shields-up` or
`shields-down` (also under `/recruits group <name>`) to force blocking or
restore automatic blocking. The order survives reload. Switching shields
from an inventory screen remains unavailable.

Assign a native supply container with `/recruits upkeep <x> <y> <z>`,
a mobile inventory with `/recruits upkeep-entity <source>`, or clear the assignment
with `/recruits upkeep-clear` (also under the group
command). Recruits visit the assigned container for food, missing equipment,
arrows and due wages; each debit is journaled with the recruit state.
Assignment forces an immediate visit, and ordinary movement orders cancel
the pending visit without forgetting the destination. Prepaid wages are
credited before collecting the shortfall, and owners receive supply failure
messages. The assignment persists across reloads and is cleared on ownership
changes.
An authored patrol route also uses its first waypoint as a resupply stop when
the leader's assigned source is within about 71 blocks. The leader shares the
source with living loaded recruits in its saved army roster, clears combat
targets and waits at least 50 seconds for forced visits to finish. A ten-minute
retry delay is bypassed for squads averaging under 25 health or 40 morale.
Assign the leader and its squad to the same named or banner group, then use
`/recruits route army-assign <recruit>` to save the nearby members' stable UUIDs.
Unloaded members remain in the roster and are resolved when they return;
new group members are not silently recruited. Use `army-show <recruit>` or
`army-clear <recruit>` under the same command to inspect or clear the roster.
Assigned companions protect their leader and rejoin after forced supply visits.
During waypoint travel they use the source four-wide, 1.75-block line formation,
with slots derived from the saved roster rather than the loaded subset. Clearing
the roster releases them to hold position on their next guard update.
Route assignments retain a stable route ID alongside their saved waypoint snapshot.
Single and double chests, barrels, shulker boxes, droppers, dispensers, chest boats,
container minecarts, and chested donkeys and mules are supported.
Chest visits open the native lid and play its sound for 30 ticks on
hosts with the viewer extension. Double chests require access to both halves; unresolved loot-table
containers and vehicles carrying passengers are not yet supported.

The upstream mod has distinct combat classes, ranged projectiles, mounted
horsemen, inventory/equipment screens, shields, siege devices, army
affiliations, raids, payroll, recruitment camps and NPC social behavior.
Bowmen, crossbowmen and nomads use ballistic projectiles and friendly
interception, with unlimited ammunition by default. Set
`"RangedRecruitsNeedArrowsToShoot": true` in `config/recruits/server.json` to
require ammunition. Arrows that consumed ammunition and lodge in terrain
can be picked up again, including after a world reload. The pickup retains
the ammunition's item components. Infinity shots cannot be picked up.
Nobles can walk to free beds in loaded terrain at night and restock when
they sleep. Full native weapon effects, charged crossbow animations and
some combat behavior remain open.
The native villager appearance and fletching-table crafting are deliberate
stock-client substitutions. Exact source-level AI/combat parity cannot yet
be claimed.

Direct hires and held-item exchanges journal the recruit state and player
inventory. Worksite hires journal the source villager, payment, population
count and recruit publication. Dismissal restores the original villager and
drops recruit gear in one journal decision. Noble purchases include the
merchant's stock and any source villager in the purchase journal.
Mounted or passenger villagers are ineligible.

The crate has targeted Cargo validation and dedicated scenarios, but package
and live gameplay validation remain coordinator gates. See
`INTEGRATION.md` for exact next steps and host interfaces.
