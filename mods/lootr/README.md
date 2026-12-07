# Lootr native port

Reference: Lootr 1.25.42.124 for Minecraft 26.3, [Fabric release](https://modrinth.com/mod/lootr/version/gVwn7m2v),
source commit `2a9c8307` on `mdg-26.3`. The released jar's SHA-1 is
`34451e642ef673386359a584c4b83d381c69d252`.
The source license is MIT; original visual/audio assets are not committed.
The optional authorized pack stages selected release artwork and localization
at packaging time from the cached JAR (see below).
The separate 26.2 build is not the engine target.

## Implemented slice

- All eight source chest, barrel and shulker block identities, with 66
  single-chest, barrel or shulker states. Copper uses the corresponding
  waxed physical template.
- Explicit `LootTable` and `LootTableSeed` block-entity fields.
- Independent saved inventories per persistent container identity and player UUID,
  with a stock 27-slot menu and staged take/insert transactions.
- An empty chest starts empty, not with arbitrary dungeon loot.
- Unknown tables fail closed without an inventory claim.
- Site and identity checks reject replaced or copied containers. Live validity
  checks use the host's stock-menu extension; they do not deserialize the
  entire inventory archive on each tick.
- Chest placement opposite the player's horizontal view, source waterlogging,
  and six-direction barrel placement. Spectator and sneak-use cannot create
  private claims; chest obstruction uses the host's chest-blocked query,
  whereas a barrel can open beneath a solid block.
- Source reference inventory NBT can clone slots independently for each
  owner. Plain custom names appear in the menu title. The main-hand key can
  satisfy native item, count and component checks or a legacy custom name.
  Unknown lock subpredicates deny access.
- Source default comparator strength 1 for all states. Trapped chests emit
  weak power in all directions and direct power below using the live menu
  viewer count, capped at 15. Closing or replacing the view releases it.
- The permission-checked `/lootr id` command reads the identity of the
  container at the player's feet or one block below.
  See the round-three results below for lock, redstone and conversion verification.

Set `config/lootr/randomise_seed.txt` to `false` to preserve a nonzero,
non-minus-one explicit seed. The default is `true`. With randomisation
enabled, or a seed of zero or minus one, each new inventory uses a fresh
random seed. This matches `ILootrAPI.getLootSeed` and
`LootrCommonConfig.Conversion.randomiseSeed`. The port's configuration file
format is intentionally not a claim of upstream config compatibility.

With `bypass_spawn_protection=true` (the release default), the live
`lootr:interact_whitelist_blocks` tag admits use of its containers inside
spawn protection. The world border still applies. Setting it to false
uses native spawn protection for all Lootr container interactions.

## Source-derived conversion requirements

The source's `MixinRandomizableContainer` queues eligible block entities when
their table is loaded or assigned, and prevents vanilla unpacking before
conversion. `BlockEntityTicker` filters the block-entity blacklist, dimension
and world-border restrictions, available conversion provider, table blacklist,
loaded chunk neighbourhood and structure restrictions. It rechecks the table
before replacement. The chest provider uses `lootr:convert/chests` (including
`minecraft:chest` and `#c:chests/wooden`).

Safe native conversion requires a host pre-unpack callback and a loaded
candidate stream, plus a compare-and-replace operation that captures the
original loot table/seed, facing, waterlogging and supported container
components, clears the original table before replacing the block, and creates
the new block entity without dropping or rolling original loot. A failure
must leave the original block and its table untouched. The source explicitly
clears the table before replacement to avoid duplicate generated drops.
Scanning every position on every tick is not a substitute.

The mod callback consults the released `lootr:convert/*` block tags in
provider priority order (trapped chest +10, ordinary chest -10, other
providers 0 in Fabric service order). Datapacks can remove a candidate
from its default provider or select another supported chest provider.
The selected state preserves facing and the same-family flag; an unsupported
destination or cross-family mapping is declined without touching the source.
The engine transaction covers single ordinary, trapped and copper chests,
barrels, shulker boxes and decorated pots under the same inventory-access
fence. It supports proposals for untouched brushable blocks. Lootr leaves
them vanilla until it has a private brush interaction.
The round-three scenarios exercised deferred single chests and dormant barrels.
Conversion checks the released block-entity blacklist against the source NBT's
type ID using the current merged datapack tags (#977). Structure policies
resolve the active tag members and check their loaded start and piece bounds
through the structure query from #974.
Native lock predicates and component titles use the host's saved item and
text codecs. Structure and table restrictions and player-break rules use
the host boundaries described below.

### Next source-matched block and lifecycle slices

`LootrConstants.BlockProperties` copies vanilla chest, trapped chest and
barrel with strength 2.5. Copper variants copy the corresponding waxed
vanilla states. `LootrChestBlock.getStateForPlacement` uses the opposite
horizontal direction, forces a single chest and preserves waterlogging.
The collision/outline shape is a 14-by-14 column of height 14 model units.
The chest refuses opening when blocked above, whereas the barrel does not.
The vanilla 26.3 `ChestBlock.isChestBlockedAt` checks redstone conduction
above and a sitting cat intersecting the block above. The port now uses
the same generic host chest-obstruction query as vanilla chests. The live
chest-states scenario verifies solid-block denial and a subsequent allowed
open. A dedicated sitting-cat and non-full conduction-block comparison
against the Java release is not recorded.
The exact registry identifiers are `lootr:chest`, `lootr:trapped_chest`,
`lootr:barrel`, `lootr:copper_chest`, `lootr:exposed_copper_chest`,
`lootr:weathered_copper_chest`, and `lootr:oxidized_copper_chest`.
Sneak-use removes the visual opener marker when permitted; it does not
regenerate loot or delete the private inventory. Spectators do not open
private inventories. The archive records the visual opener marker separately
from the private claim; sneak-use clears it without rerolling the inventory.
The companion receives only the viewer's visual marker, including when a
loaded viewer changes scoreboard teams. Refresh clears the marker after the
archive update succeeds.

Upstream refresh and decay are opt-in: both default to 6000 game ticks, with
empty table/dimension filters and both global switches disabled. Start on open
by default, not on an arbitrary ticking container. Enabled expiry processing
also runs while loaded; it must use persisted world game time, not process
uptime. Refresh deletes all private inventories and visual opener markers,
without reusing transaction IDs. Decay destroys the container (default) or
replaces it with its corresponding vanilla block when configured. The source
administrative commands are `/lootr refresh`, `/lootr decay` (stand on
the target) and `/lootr cclear <entities>`; the latter requires the
permission-checked entity argument interface. A strict policy parser and
absolute persisted deadlines now exist, with atomic archive refresh and
non-reused claim IDs. Refresh is wired to the required `GameTime` extension
and refuses access if the persisted overworld clock cannot be read. Loaded
block events rehydrate the timer index, with at most 16 due/probe sites per
dimension per tick. Unloading removes the transient queue entry, not the
saved timer. Open also checks the absolute deadline, so an unloaded
container cannot expose an expired inventory. A successful shard write
invalidates the old menu epoch; late clicks cannot reuse the retired IDs.
The refresh tick does not scan world blocks or decode shards on every
menu validity check.
An open menu also carries its earliest tick-managed absolute expiry, and
the change callback rechecks that deadline against the live archive before
persisting an update. During a guarded decay reservation the old menu is
unusable. Open-only expiry remains deferred until the next use; scheduler
metadata probes do not expire an inventory.
Manual timer resets and tick-started timers update the live view deadline
only after their archive write succeeds.
Reopening an unchanged private claim skips the redundant saved-data write.
With the opt-in start-while-ticking filter enabled, claimed but currently
unscheduled sites are reprobed every 200 game ticks (subject to the same
budget) so changed loot-table metadata can start a timer without a block
state change.

Optional `config/lootr/lifecycle.txt` uses strict port-specific key/value
syntax. Missing file means upstream defaults. For example:

```text
# Opt in globally, or use comma-separated filters instead.
refresh_all=true
refresh_value=6000
refresh_perform_while_ticking=true
refresh_start_while_ticking=false
# refresh_loot_tables=minecraft:chests/simple_dungeon
# refresh_loot_table_modids=minecraft
# refresh_dimensions=minecraft:overworld
```

The released `break_mode` values are `default`, `always`, and `never`.
For the eight supported container blocks, a loot table or data-reference
inventory triggers protection: default requires sneaking in survival and
creative; always permits destruction; never permits only sneaking creative
players. Unconfigured containers are unaffected. The native pre-destruction
permission callback does not generate loot or assign identities on a denied
attempt. It requires the shared player block permission extension (#540).
Datapack `prevent_break`/`enable_break` tag overrides use the released nested
block tags and the host's current merged datapack memberships. Removing a
container from the prevention tag or adding it to the enable tag permits
destruction even if it contains private loot. Missing prevention-tag data fails
closed. Fake-player overrides, source mining-progress cancellation, localized
messages, and minecart protection are not covered by this slice. Denials use
the released English message text and aqua style unless styling is disabled,
and leave the block and its loot intact.

The eight supported blocks now ship the release's block loot tables, using
the host datapack loot-table format: permitted survival destruction drops the
corresponding vanilla container (waxed for copper variants), subject to the
native explosion survival condition. The tables request only the custom name
component, never private contents or Lootr identity. Creative destruction
uses the native no-drop path. The default break scenario checks a vanilla
chest drop, no private loot, and no creative barrel or reference-item drop.
The custom-name transfer and live scenario still require runtime verification.

The opt-in `should_drop_player_loot` setting publishes the breaking
player's stored contents with the ordinary block drops and removal in one
journal decision. `break_to_drop_loot` settles the player's private contents
on a denied non-sneaking mining attempt and leaves the block in place. Both
options use the exact loaded entity and persisted archive preimages. A
repeated denied break cannot publish the same items again. Both settings
default to disabled.

All three fresh/restart scenarios passed on shared server `708ecbb610b4`
with seed 20261126 and package SHA-256
`D64231ADEEA3278CC0DBECFF1E63F5C01D531B629E74C4CDA5B1B85E16C5C611`:
`run/w9-lootr-break-default-v4/scenario.log`,
`run/w9-lootr-break-never-v1/scenario.log`, and
`run/w9-lootr-break-always-v1/scenario.log`. They check denied survival
destruction and warnings, permitted ordinary and sneaking destruction,
creative reference protection, and configuration persistence across restart.
The initial default fixtures failed to reach the survival permission callback
reliably; the corrected fixture uses haste to overcome the bot's mining
speed penalty and verifies that a denial actually emits its warning.

The fresh `lootr-break-tags` scenario passed on shared server `63386bef0035`
with seed 20261126 and debug package SHA-256
`044CEA343931EC39040BF34321D84A891D961AD3B832C549C001361644E94F60`.
The world datapack explicitly enables the chest and replaces the nested
barrel prevention tag with an empty list. Both loot-table containers break
without sneaking, while the trapped chest remains protected and emits the
release warning. All three checks pass again after restart.

`/lootr refresh` is permission level 2, targets the block at the player’s
feet or one below, and resets its persisted deadline to the configured
delay. Tick expiry requires a prior private claim; opening an already-due
container also refreshes even when tick expiry is disabled. The configured
duration does not extend an existing timer on ordinary re-open.

The release's `lootr:blacklist`, `lootr:whitelist`, `lootr:refresh` and
`lootr:decay` structure tags are loaded from the current datapack registry.
Conversion respects the first nonempty restriction tag, including the
release's inverted whitelist check. Matching uses loaded structure start
bounds expanded by eight blocks, the desert-pyramid basement bounds, and
optionally expanded piece bounds (`perform_piecewise_check=true` by
default). An unavailable structure query defers restricted conversion and
does not start a tag-based timer. Tag decay uses guarded replacement when configured and durable block removal
with ordinary drops by default.
The released refresh and decay start, ongoing, and completion messages use
the native action bar, with red/blue bold styles by default. The server-wide
`disable_message_styles`, `disable_notifications` and
`maximum_notification_delay` options reproduce the overlay wording and
threshold (600 ticks by default, -1 for unlimited). The companion applies local notification and particle preferences. See
the client settings below.

`tick_delay` (default 20) sets the scheduler's probe interval together with
a stable 0..20-tick offset derived from the container ID. Existing absolute
deadlines and view validity remain authoritative; loaded events may probe
immediately and the bounded work queue can delay expiry under load.
The release names `perform_refresh_while_ticking`,
`start_refresh_while_ticking`, and their decay equivalents are accepted
alongside the original port keys. `randomise_seed` in this file overrides
`randomise_seed.txt`; `pinned_team_resolver` accepts the built-in
`minecraft:vanilla_default` resolver, a registered native provider's ID,
or the default selector.

The new source path supports opt-in no-drop decay with
`replace_when_decayed=true` and requires the host's
`ContentEntityReplacement` extension in that configuration. For example:

```text
decay_all=true
decay_value=6000
replace_when_decayed=true
decay_perform_while_ticking=true
```

`/lootr decay` (permission level 2) starts a persisted deadline. Both open
and tick expiry use the exact block-entity snapshot. By default the block
drops are rolled and journaled with removal, leaving water when waterlogged.
With replacement enabled, the container changes to its corresponding vanilla
state. Exposed copper becomes a waxed exposed copper chain as in the release.
The old private archive stays bound to the retired identity and its stacks
are excluded from ordinary block drops.

## Persistence scaling

The frozen v1 package uses one save-global key. The v2 package split it into
64 container-ID-prefix shards. The current package splits those into 256
UUID sections and uses a durable initialization manifest,
lazy legacy migration, and one-shard menu transactions. The shard is encoded
in the non-reused menu ID; site bindings survive inventory resets. Migration
preserves previously claimed empty inventories and allocation high-water
marks. Once all legacy-bearing shards are initialized, the old payload is
retired. The v2 source has passed unit tests and live fresh-world protocol
scenarios. A live v1-to-v2 upgrade still needs verification; see
[PERSISTENCE-DESIGN.md](PERSISTENCE-DESIGN.md).
The host limits a value to 8 MiB, the whole saved-data file to 64 MiB,
and the key count to 4096. Sharding reduces hot-path work but still shares
the global file-size and flush limits. True large-world parity
requires region/container-scoped persistent records and host-atomic per-record
commits, analogous to the source's `LootrSection` organization.

Native saved-data menu clicks now require the host's durable checkpoint
extension (#474, #407) at mod start, including the exact before-image (#431).
The host journals the player inventory and cursor with the one-shard archive
after-image, fences that archive until the checkpoint is acknowledged, and
recovers an interrupted commit on login. Nonparticipating save roots and
unsafe transactions fail closed. This guarantee applies to native menu clicks,
including journaled world-item throws (#484), not arbitrary world/block-entity
replacement or world-item spawning outside a native menu transaction.
Every inventory click compares all occupied and empty slots with the current
private archive record under its mutation lock. Unavailable, stale or malformed
preimages reject the entire click, including its proposed player/cursor changes.
The comparator preserves all item components, treating only NBT compound order
and absent versus empty component compounds as equivalent. Exact preimages
alone would not establish crash-atomic transfers; the joint host journal is
required as well. The host's world-entity transaction path (#484) journals
native-menu throws before publishing their exact item entities; the host
scenarios cover slot and outside-window cursor throws, injected termination,
and repeated recovery. Lootr-specific release parity and graphical checks
remain separate.

## Scenarios

Verified against the November 27, 2026 development host using the Rust
protocol bot: personal chest, configured generated chest, unknown table,
cursor close, copied identity, replacement with a held cursor, and malformed
identity. These are not graphical client tests. The UUID path uses the
native entity UUID, matching the host's inventory transaction owner.
The generated-chest scenario exercises an explicitly configured Lootr chest,
not automatic vanilla-container conversion.

- `lootr-personal-chest.txt`: empty chest, deposits, separate player inventory,
  restart, withdrawal.
- `lootr-generated-chest.txt`: explicit deterministic test table, concurrent
  players, take isolation, range close, restart, replaced chest identity.
- `lootr-unknown-table.txt`: invalid table refuses to open, repairing the
  table in place permits generation.
- `lootr-cursor-close.txt`: right-click splitting, insertion, closing with
  a held cursor stack, restart and exact item conservation.
- `lootr-multiplayer-claims-restart.txt`: three simultaneous owners, each
  changing different private slots, and recovery of all three after restart.
- `lootr-preimage-cas-restart.txt`: successive deposit, cursor and withdrawal
  transactions across a normal restart; not a stale-preimage fault injection.
- `lootr-reload-cursor.txt`: reloading the backing block entity invalidates
  the old view and returns its cursor, preserving the claim after restart.
- `lootr-copied-identity.txt`: copied UUID at another position denied to
  both existing and new owners; the original chest remains intact.
- `lootr-migration-before.txt` and `lootr-migration-after.txt`: v1 to v2
  same-world upgrade, two shards, preserved empty and partial claims,
  item conservation and another restart. Run the former with the old
  package and `-Keep`, then the latter with the new package and no
  `-Fresh`. Do not downgrade the upgraded save.
- `lootr-chest-states.txt`: player placement facing and source waterlogging,
  obstruction/spectator/sneak denial followed by a first valid loot claim,
  and state persistence across restart.
- `lootr-variants.txt`: explicit variant menus, barrel obstruction exception,
  independent reference inventory clones, and restart persistence.
- `lootr-negative-metadata.txt`: unknown item and duplicate reference slots
  are repaired in place, unsupported lock denies access, valid repaired claim
  persists exhausted on restart while another player receives the full copy.
  The new claim path verifies stack decoding with the host before persistence;
  counts beyond the effective maximum are rejected, not silently truncated.
- `lootr-refresh-restart.txt`: auto refresh across restart, daylight-clock
  changes, two independent exhausted claims and held-cursor menu invalidation.
  Preseed the dedicated run's `config/lootr/lifecycle.txt` with the settings
  in the scenario header and run with `-Keep`, **without** `-Fresh`.
  Requires the new GameTime host; verified at checkpoint `48c875d`.
- `lootr-refresh-permission.txt`: explicit admin timer with no automatic
  filter, denied ordinary player command, and open-only expiry. Preseed its
  dedicated run configuration as stated in the header. Verified at `48c875d`.
- `lootr-decay-replace.txt`: guarded no-drop decay of barrel and exposed
  copper chest, exact destination state, empty vanilla inventory, untouched
  unclaimed neighbor, held cursor conservation and restart. Preseed its
  dedicated configuration per the header. Requires the new replacement
  extension. The first run proved both swaps and item conservation, but
  failed three assertions; see the evidence below.
- `lootr-decay-stale-guard.txt`: independent ABI fixture captures an exact
  snapshot, rejects a stale incarnation with identical state/NBT, rejects
  changed NBT with the same incarnation, and accepts a fresh snapshot.
  Build the small fixture with
  `tests/fixtures/abi-content-replacement/pack.ps1` before running.
  Passed the stale-incarnation, changed-NBT, replacement and no-drop
  assertions; see the retained evidence below.
- `lootr-migration-fixture-setup.txt` and `tests/fixtures/lootr-legacy.py`:
  a schema-derived legacy save fixture for the same migration-after scenario.
  Its provenance and exact commands are in [PERSISTENCE-DESIGN.md](PERSISTENCE-DESIGN.md).

The original `lootr-variants.txt` passed on the cached host on 2026-11-27
at checkpoint `f68c6bf` (retained `run/lootr-variants-f68c6bf/scenario.log`).
On the GameTime host, `cargo test -p lootr` passed all 27 tests and the
release package built. The negative metadata case passed (retained
`run/lootr-negative-gametime-05f0167/scenario.log`). The first refresh
restart case preserved exhausted claims before expiry, refreshed both
players afterward, and conserved the held stick on the server. It exited
1 solely because the bot's cursor assertion requested a cursor packet
after the container had closed (the bot clears its cache on close).
The scenario now asserts an untouched marker in the player inventory
instead, with the exact server item-count check retained. Both corrected
refresh and permission scenarios passed on the new CAS/GameTime host
at checkpoint `48c875d`; all 29 unit tests and the release pack passed.
Retained logs: `run/lootr-refresh-restart-48c875d/scenario.log` and
`run/lootr-refresh-permission-48c875d/scenario.log`.
Original evidence: `run/lootr-refresh-restart-05f0167/scenario.log`.

The guarded decay run at `48c875d` exited 1 with three failed checks.
Both destination states and the untouched neighbor were confirmed before
restart; no item entities, exactly one recovered stick and an empty
vanilla inventory were observed. The missing-NBT commands returned
"Found no elements matching LootrId" and "Found no elements matching
LootTable", rather than the harness's expected "Test passed".
The barrel's exact `open=false` check failed after restart following
an immediate stop after closing the vanilla menu. In Pumpkin,
`BarrelBlockEntity::on_close` decrements the viewer count; the block
state changes only on the next block-entity tick via
`ViewerCountTrackerExt::update_viewer_count`. A stop before that tick
can persist an open barrel. The corrected regression now checks
`open=false` before stopping and again after restart (without relaxing
the state assertion). Immediate-stop close persistence remains a
shared vanilla-host issue, not proven fixed by this scenario change.
Original log: `run/lootr-decay-replace-48c875d/scenario.log`.

`lootr:tests/full_chest` is a port-authored deterministic fixture with 27
unstackable vanilla wooden swords. It is not an upstream loot table.
The full-chest fill removes slot-placement randomness from these assertions;
it does not test Java/Rust RNG sequence equivalence. The scenarios need
the host's container loot and validated-menu interfaces.

### 2026-12-01 lifecycle and archive validation checkpoint

Source: Fabric 26.3 release 1.25.42.124. Implementation checkpoint
`1e1d517f4862175d761d3c57f910da0fa5f7e39f`, engine gitlink
`34c69e9e89bdcc71befec3ac2bc46c44e721120c` (engine tree `10ad761367ca`).
The gated workspace check passed, including all 54 Lootr unit tests.
The incremental debug `target/mods/lootr.mmc` had SHA-256
`25340f4fe43b2d2ca0a46bbc65af603494c63bbb67d029f8a429a767e1a7bced`
and was exercised by Java protocol bots on the cached 26.3 server.

- `lootr-refresh-live-reset`, `lootr-refresh-restart` and
  `lootr-refresh-permission` passed: reset a live deadline from a separate
  operator, deposit after the superseded deadline, then refresh at the new
  deadline; preserve held cursor and enforce open-only policy and permission.
- Negative metadata, malformed identity, unknown table, variants, chest
  states, personal chest, three-player claims/restart and reload with held
  cursor passed. Logs are `run/w9-lootr-<scenario>-v2/scenario.log`.
- The seed-42 unopened desert-pyramid chest is at `-1366 61 -1748` on
  this engine. An independent no-mod fresh generation confirmed its exact
  `minecraft:chests/desert_pyramid` loot table and signed seed
  `-8773423429453596889`. The fresh Lootr world had the identical table and
  seed, converted block, and stable identity on restart. Run
  `lootr-worldgen-baseline-exact` and `lootr-worldgen-conversion` with
  `-Seed 42`; logs end in `-v3/scenario.log`. The initial `-v2` runs failed
  at an obsolete y=64 coordinate, including without the mod; the new
  position and seed were recovered from the no-mod region NBT.
- `lootr-decay-stale-guard` passed the stale-incarnation, changed-NBT,
  fresh replacement and no-drop assertions on the same engine. The debug
  ABI fixture hash was
  `08d4e574c3c4abc6fb657577873beb84adf98ba2bf3b8f061f4330cea6914a69`.
- `lootr-decay-replace` passed the corrected complete regression, including
  the exact closed barrel state after restart, held stick conservation,
  copper replacement and the untouched unclaimed neighbor.
  Log: `run/w9-lootr-decay-replace-v2/scenario.log`.
- The synthetic v1 migration archive (2,913 bytes, SHA-256
  `8d017727fbeaa951a3a50bd1ec819811cb6e55f826412da7d771166ea4f531b8`)
  passed `lootr-migration-after`: Alice's exhausted and partial claims,
  Bob's different claim and exact item counts persisted after migration and
  another restart. The fixture derives and checks vanilla offline UUIDs.
  Log: `run/lootr-migration-fixture/scenario.log`. This is a schema-derived
  fixture, not a successful historical-DLL upgrade.

This checkpoint establishes orderly restart and lifecycle behavior; the
host-backed exact trial preimage and forced-termination recovery scenarios
remain outstanding under #407. The filesystem journal tests are not evidence
of a live atomic player-inventory checkpoint. Graphical client checks are
listed in `docs/CLIENT-CHECKS.md`.

### Live preimage integration (2026-12-01)

The gated debug package (558274 bytes, SHA-256
`940A733950C262AB45198313E93800C9C8875E9D76EF4963996789113835A923`)
passed `lootr-preimage-cas-restart` and `lootr-component-preimages` on
shared server `750e9769b49a` (seed 20261126, port 25720).
The first regression conserved seven diamonds across successive clicks and
restart, while a second player's private view remained empty. The second
deposited two distinct named diamond stacks (7 and 3), split and recombined
the cursor, restarted, withdrew both stacks, and checked the exact custom
data markers 71 and 32 and total count 10. No preimage rejection occurred on
valid clicks. The existing archive unit tests explicitly inject stale
components, occupancy and slot count; these protocol scenarios exercise valid
host preimages, not a live stale-image injection. Forced termination and
durable player/cursor checkpoint integration was completed in the subsequent
checkpoint slice below.

### Durable native menu checkpoints (2026-12-01)

Gated debug package: 558778 bytes, SHA-256
`9C1E9A44601DDF522FC19AE597828AD40BD44166D914E7DAE42F230782D0B43C`;
shared server `690f7e68c198`. `lootr-checkpoint-boundaries` v2 passed all
four injected process termination points, plus interrupted login recovery.
Before the durable commit, the chest retains seven diamonds and an empty
cursor. After a committed split, it retains three and recovers four on the
cursor; an additional crash during recovery does not change that outcome.
The retirement-boundary replay preserves the recombined seven, and two final
restarts verify the same count and exact custom data marker 71. The v1 test
incorrectly expected the bot to finish login before a recovery-time crash;
v2 explicitly tests that boundary and a separate live-click interruption.
`lootr-checkpoint-fence` v1 passed with two players sharing one shard:
Bob's withdrawal was rejected while Alice's checkpoint was pending,
and succeeded after her login recovery. Both separate inventories remained
intact (seven diamonds with marker 71 and five gold ingots with marker 52),
including another restart and empty private claims. The retained scenario
logs are `run/w9-lootr-checkpoint-boundaries-v2/scenario.log` and
`run/w9-lootr-checkpoint-fence-v1/scenario.log`.
This is not evidence of crash-atomic block replacement or world item drops.

### Conversion restrictions and private world-drop regression (2026-12-02)

`config/lootr/lifecycle.txt` accepts `dimension_whitelist`,
`dimension_blacklist`, `modid_dimension_whitelist`,
`modid_dimension_blacklist`, `loot_table_blacklist`,
`loot_table_modid_blacklist`, and `loot_table_force_whitelist` as comma-separated
IDs or namespaces. Dimension blacklists take precedence over whitelists;
an exact forced loot table bypasses the exact table blacklist (including
the built-in entries), but not a namespace blacklist. The filters run
before assigning a new container identity or requesting replacement.

The retained debug package (SHA-256
`6BA6F72B2EDA2D891032ECC183E4BCA3F4E1B5315E13463C69B6CBE12FC8E476`)
passed `lootr-conversion-restrictions` v1: a denied vanilla chest stays
unchanged with its original seed, and two allowed tables remain converted
across restart, including the checked forced table's original seed. The same package passed
`lootr-durable-world-drops` v3 with forced termination before slot-throw
entity persistence and after outside-window cursor-throw entity persistence.
Bob's private claim remained empty; he recovered exactly seven diamonds
with custom data marker 71 and three gold ingots with marker 32, while Alice
retained two gold ingots in her claim. The final restart preserved Bob's
counts and found no matching marked item entities. The first recovered throw
was moved clear of the second login to prevent ordinary player pickup from
interfering with the fixture. The crash test used the standard scenario
harness with a local 120-second process-exit allowance instead of 15 seconds;
the scenario assertions and crash injection remained unchanged.
Logs: `run/w9-lootr-conversion-restrictions-v1/scenario.log` and
`run/w9-lootr-durable-world-drops-v3/scenario.log`.
The rebased root workspace gate at `6dd8afbb` printed `check: passed`.
The fresh debug build (561013 bytes, SHA-256
`A088C3C7C24B47B191C7CFF74C977265450BDD6E43FFF074CCC1ADFB67BE9D30`)
repeated both complete scenarios successfully on shared server `8ca489424864`
(seed 20261126, port 25720). Logs:
`run/w9-lootr-conversion-restrictions-v2/scenario.log` and
`run/w9-lootr-durable-world-drops-v4/scenario.log`.

Set `disable=true` in `config/lootr/lifecycle.txt` to stop automatic
conversion without disabling existing Lootr containers. Default: `false`.
This follows the release's `Conversion.disable` and `BlockEntityTicker`.

Set `check_world_border=false` in the same file to allow conversion outside
the world border. All 25 chunks in the conversion neighborhood must already
be loaded when this option is off. The default (`true`) keeps the border
restriction and skips wholly out-of-border neighbors when checking readiness.
The fresh gated debug package (560965 bytes, SHA-256
`26FFAB0235F8611A92E9DAEBCA7892596FBCD1CED0B39F9C128C56B3B4721216`)
passed `lootr-conversion-disabled` v1 on shared server `ef192e716cb1`:
the vanilla chest retained its original seed and type, while an explicit
Lootr chest stored seven diamonds before and after restart. The full root
gate at `1c1a6283` printed `check: passed`. Log:
`run/w9-lootr-conversion-disabled-v1/scenario.log`.

### Administrative selector clear (2026-12-02)

`/lootr cclear <entities>` uses the operator-protected command selector,
ignores non-player targets and clears each selected player's private claims
across initialized and legacy-bearing shards. Successful writes preserve
container bindings, allocation high-water marks and other owners' claims.
Affected live menu epochs are retired after the shard commit, allowing the
host to return held cursor items. Each changed shard is committed separately;
a fenced or failed shard reports partial completion rather than global success.
`/lootr clear <profile>` resolves a name through live players and the server's
profile cache. It also accepts an explicit compact or hyphenated UUID when
the command source has a world. An explicit UUID identifies the stored owner
directly.

The full root gate at `e97d14c2` printed `check: passed`, including legacy
migration and partial-commit retry unit regressions. The gated debug package
(565980 bytes, SHA-256
`F9F5416DEAF5C75B6319B8DA68DC91E5E96BA633969FA5FDD83442A557714F76`)
passed `lootr-cclear` v1 on shared server `ef192e716cb1`, seed 20261126,
port 25720. Alice's two claims were cleared, three gold ingots held on the
cursor returned to her inventory, a repeated clear reported no inventories,
and Bob's four emeralds remained in his own claim after restart. Both cleared
chests reopened empty. Log: `run/w9-lootr-cclear-v1/scenario.log`.
The round-four real-client cursor-clear scenario also verifies automatic
screen closure and exact correction of the held cursor stack.

### Scoreboard team inventories

`team_loot=true` in `config/lootr/lifecycle.txt` opts into the released
MinecraftDefaultTeamResolver behavior (default: false). Team members share
the inventory and opener marker keyed by Java's version-3 UUID of the
scoreboard team's UTF-8 name; unteamed players retain their individual UUID.
Sneak-use and selector clearing resolve the same owner. Open menus are
invalidated when the resolved owner changes, and clicks recheck the owner
and exact inventory preimage before committing. Concurrent viewers of the
same claim share one host inventory and receive slot changes on the next
screen sync. The team-viewers scenario checks simultaneous viewing and
invalidation when a player leaves the team and passed on the integrated server.
Native add-ons may register third-party team resolvers through
`moddedmc_api::services::lootr_team` (declare a dependency on `lootr`).
Set `pinned_team_resolver` to the resolver's resource ID, or leave it
empty to select by priority. The default scoreboard resolver has priority
-1000. A missing pin logs a warning and uses priority selection. A
resolver that declines a player denies access rather than changing
the claim owner. Resolver selection freezes on first use. The selection
logic has a unit regression. The independently built native add-on in
`tests/fixtures/lootr-team-resolver` passed the team-provider scenario:
Alice withdrew seven diamonds, Bob reopened the same exhausted inventory
after restart and deposited a stick. Log:
`run/lootr-r4/team-provider-retry/scenario.log`.

### Comparator configuration (2026-12-02)

`power_comparators` in `config/lootr/lifecycle.txt` defaults to `true`.
The released API returns strength 1 when enabled and its supplied default
(0 for every registered variant) otherwise. Both configurations retain
analog-output support and register the appropriate strength for every state.
On shared server `3c624f9697de`, the fresh gated debug package (565922 bytes,
SHA-256 `4FDE1362C4A8A3C317568AE42B5373DA417EFEB472A3AF45CA6704681FF85103`)
passed the default and disabled comparator scenarios with all seven block
types before and after restart. The scenarios place the comparator first,
then its input block, to trigger a neighbor update; placing the comparator
last in the initial fixture left the final comparator stale. That separate
engine placement behavior is not claimed fixed here. Logs:
`run/w9-lootr-comparators-default-v2/scenario.log` and
`run/w9-lootr-comparators-disabled-v2/scenario.log`.

With `custom_trapped=true`, a reference-inventory chest, barrel or
shulker uses the same native menu viewer count and neighbor updates as
the trapped chest. Ordinary generated and empty non-trapped containers
produce zero power.

### Blast resistance configuration (2026-12-02)

The released `Breaking.blastResistance` option is available at startup in
`config/lootr/lifecycle.txt` as `blast_resistance=none` (default),
`blast_resistance=resistant`, or `blast_resistance=immune`. The corresponding
explosion resistances are 2.5, 16 and `f32::MAX`; `LootrConstants.BlockProperties`
sets hardness and the default resistance to 2.5 even for the copper variants.
The separate native material and physics registrations retain mining hardness,
inherited tool requirements and sounds. The three scenarios exercised all seven
registered containers on shared server `3c624f9697de` with package 569982 bytes,
SHA-256 `8AD8FC9A8B3731D0E88E15B70D4E6769743B6CF2B5B5DB1930F96DFE7D16F546`.
All 63 block checks passed (placement, blast outcome and restart). The initial
power-4 blast within a resistance-16 block sometimes exceeds its resistance;
the corrected v2 fixtures use power 3 for the default and resistant controls,
and power 12 for immune. These are block survival checks, not validation of
private-inventory drop or player-break policy. Logs: `run/w9-lootr-blast-none-v2/`,
`run/w9-lootr-blast-resistant-v2/`, and `run/w9-lootr-blast-immune-v2/`.

### Unresolved loot table notifications (2026-12-02)

`report_unresolved_tables` in `config/lootr/lifecycle.txt` defaults to true,
matching the release. If the host cannot resolve or generate a table for a
new claim, the server logs its name, dimension and position; the player
receives a plain system message unless notifications are disabled. Unlike
the release's empty-table fallback, the native port deliberately fails closed
without claiming an empty inventory, so a repaired datapack can still supply
the intended loot. The host checks the active table registry without rolling
after a failed roll and logs a specific resolution failure for a missing
table. This applies to block inventories, loot minecarts, decorated pots and
brushables. On older hosts or if the table exists, the log retains the general
resolution or generation error. The gated debug package (571710 bytes, SHA-256
`C8C8D7901632BDEBB3E6364FB20097EA5BCCEA8200A84320E3E0C21BDB725965`)
passed both v2 scenarios on `3c624f9697de`: enabled chat, disabled chat with
server warning, successful repair, single sword withdrawal and persistence of
the emptied slot after restart. Logs `run/w9-lootr-unresolved-notification-v2/`
and `run/w9-lootr-unresolved-silent-v2/`. Localized/styled feedback and source
empty-table claim parity are not asserted.

### Conversion provider tags (2026-12-03)

The released provider order and all 15 block/block-entity conversion tag
files were checked against the Fabric 1.25.42.124 JAR. The gated debug
package (586708 bytes, SHA-256
`59A9B259662AC63C8C93A37B3F18862995B11D0C37F45C89D6AB85B2B5C261BC`)
passed three fresh/restart scenarios on shared server `0cb912a141fd`:
`w9-lootr-conversion-provider-tags-v2` preserves a vanilla east-facing chest
and seed 12345 when the provider tag is replaced with an empty list;
`w9-lootr-conversion-provider-priority-v1` selects the trapped provider over
the ordinary chest provider, preserves facing and seed 34567, and persists
the emptied private slot; `w9-lootr-deferred-conversion-v2` confirms default
conversion and private inventory persistence. Logs are in their respective
`run/` directories. Structure restrictions now use the host capability from #974.

### Advancement criteria

The port registers all 16 criterion IDs from the Fabric release and ships its
21 advancement definitions. Opening a supported chest or barrel for the first
time as the actual inventory owner fires the corresponding criterion after a
successful claim and menu open. Sneak-use does not reset actual opener
membership; refreshing a container does. The direct criteria use the host's
generic custom criterion interface. The mod registers the release's native
`lootr:looted_stat` per-player counter, imports any previous sharded score
on the first new award, and fires the exact score
criterion after each new successful private claim. The released 10, 25,
50 and 100-container milestones can therefore work across normal restarts.
Existing claims do not contribute retroactively. A new claim records the
absolute progression target and criterion bits in the same durable shard
decision as the claim. Projection into native player statistics and
advancements follows that decision and is replayed on login if interrupted.
The counter is stored by resource ID in native player data. With the companion,
Statistics > General displays it as
**Containers and entities looted**.
Native advancement completion events fire the released `lootr:advancement`
criterion with the completed resource ID, including chained milestones.
Block and entity container triggers cover the registered chest, barrel,
shulker, pot, brushable, minecart and frame variants. Original
background artwork is not included.

### Centennial Trophy

The released `lootr:trophy` block and epic block item are registered with
four horizontal facings, player-relative placement, strength 15, metal
sound, non-occluding geometry and light emission 15. The collision boxes
round the source's half-sixteenth bounds outward to the SDK's whole-unit
shape representation. A newly authored gold model uses vanilla textures;
the original art is not shipped. Both block-drop and reward loot tables
are included. The hundredth-claim advancement uses the released reward
table. Its completion callback records a pending trophy and atomically
commits its delivery receipt and inventory or overflow item. A pending
receipt is retried on login. The forced-crash scenario verified one delivered
trophy after a restart.

### Administrative opener and owner views

`/lootr openers x y z` lists actual saved claim UUIDs and known player names,
independently of the visual marker. The host's command ABI supports absolute integer
coordinates. `/lootr open_as <player-name>` resolves live and cached names.
It and
`/lootr open_as_uuid <uuid>` open an existing inventory in the container
at or immediately below the operator. They do not create claims or award
progression. The managed operator view binds the acting player, target
owner, container incarnation, site, epoch and deadline, and uses the
same exact preimage and durable inventory transfer as ordinary views.
An offline owner's UUID can be supplied directly, including a shared
team UUID. A stale view fails closed; reopen after another viewer changes
the inventory.

### Shulker boxes

`lootr:shulker_box` supports six placement directions, an independent
27-slot inventory, half-block lid clearance, first-open criteria, the vanilla
open statistic and the released name-only vanilla shulker drop. The companion
renders the vanilla animated lid. The server pushes entities along the opening
lid's swept volume over ten ticks. The port uses the generic chest menu and
an animated collision shape that expands into the lid's swept volume.
The shulker scenario verified the push, item support on the extended lid,
release on closing and independent private claims across restart.

### Explicit loot container creation

Operators and the console can use `/lootr chest <table>`, `/lootr barrel <table>` and the
equivalent literal for each supported block identity, including `shulker_box`.
The command uses the resolved source position and rotation, including
`execute positioned`. It places the variant in a loaded air cell and
assigns a fresh identity and seed. A failed metadata edit can leave an empty
block. Explicit IDs are checked against the active loot registry. The
no-argument form samples the release's archaeology, chest, fishing and pot
table prefixes.

### Native archaeology and entity containers (release 1.25.42.124)

- Native deferred conversion accepts untouched single ordinary, trapped
  and copper chests, barrels and supported shulker states under the same
  saved-record/inventory-access fence. Unopened decorated pots now convert
  with their loot table, seed and decorations preserved. The engine can also
  propose untouched brushable sources, and Lootr registers sand and gravel
  destinations. `/lootr force_chunk`, `/lootr force_radius <chunks>` and
  `/lootr force_all` requeue loaded ticking chunks through the same conversion
  policy and inventory fence. Populated single chests, barrels and shulkers
  can be explicitly converted with their slots and item components intact.
- Decorated pots now register a private single-slot claim on player attack
  and use, with one guarded archive decision for the loot and four
  decoration drops (including an empty loot roll). Repeat opens do not
  publish again; pot claims cannot refresh or decay. Player-owned projectile
  impacts can claim a pot from beyond direct interaction range. The claim
  reads the release's `LootrDecorations` stacks or the converted vanilla
  `sherds`, preserving stack components. The native movement hook uses the
  half-height shape for the owning player and dropped items. The companion
  applies the private outline, half-height vanilla pot model, wobble and
  claim-specific break effects. Observers within 16 blocks hear the
  insert-fail sound and see dust. The real-client scenario verified the
  owner's break sound, visible loot and the changed outline.
- Suspicious sand and gravel start native held-brush use and count ten
  strokes on held ticks 5, 15, 25 and so on. A click alone cannot progress
  a claim. Each loaded block incarnation has one active brusher, and
  progress begins to decay after 40 idle ticks. The first accepted stroke
  reserves the owner's loot. The final stroke journals the brush wear,
  settled claim and drop together. Each stroke sends dust to the brushing
  player only. The sweep uses the player's configured main arm and active hand.
  Loot emerges at the face where that owner began their current brush sequence.
  Brushing takes the first stack before slot distribution and caps its drop
  at a random count from 10 to 30.
  Unsupported blocks fall by default. The landing keeps their identity and
  relocates the private archive bindings and claims in the same journal decision
  as the landed block. A failed landing drops no item. Set
  `brushables_self_support=true` in `lifecycle.txt` to keep new blocks stationary
  when their support is removed.
- Native loot chest carts reserve their loot table and expose private menus
  bound to the entity UUID and loaded identity. Structure item frames
  reserve the reference item, hide it for owners who already claimed it,
  and checkpoint the source before committing private drops and the claim.
  `/lootr cart [table]` creates a native chest cart with its table already
  reserved. Structure frames respect `convert_structure_item_frames`, the
  released entity type tag and the item blacklist, which excludes maps.
  Eligible frames with the scoreboard tag `lootr:lootr_can_convert_item_frame`
  also convert on admission.
  Moving carts persist refresh and decay deadlines against the game clock.
  The native tick processes enabled background timers, and opening also
  checks for expiry. Cart removal, replacement with an empty vanilla cart
  and private break drops use the recovery journal.
  End-ship Elytra markers have their own conversion policy. By default they
  admit private frames independently of `convert_structure_item_frames`.
  Set `convert_elytras_to_item_frames=false` and
  `convert_elytras_to_chests=true` to generate the Elytra chest instead.
  `item_frames_self_support=true` keeps reserved frames attached when
  their backing block is removed.
- `enable_fake_player_break=true` lets native server-owned simulated players
  bypass Lootr's break setting. `save_mode` accepts `always`, `smart` and
  `when_opened`. It controls initial bindings for converted blocks. The
  `smart` default recognizes the release's hosted-server environment flags.
  Claims use 256 save-global sections keyed by the first byte of the
  container identity. Existing single-key and 64-shard saves are upgraded
  as their sections are used.
- The host provides native named statistics, advancement-completion
  callbacks and advancement loot rewards. After one private claim, the real
  client displayed **Containers and entities looted** with value 1 in
  General Statistics.

### Round three verification

1. **Registration.** The legacy command builder rejected typed identifiers
   and disabled Lootr with registration code 1. The typed tree builder
   loaded the package and registered all 12 content blocks and `/lootr`.
   Two concurrent viewers drove trapped redstone through 0, 1, 2, 1 and 0.
2. **Brushable loot.** The falling-block and forced-crash scenarios passed.
   Recovery restored one drop, one point of brush wear and the sand
   criterion. A repeat attempt neither spawned another item nor damaged the brush.
   Only the brusher received dust packets in the two-bot run. The companion
   showed one wooden sword preview with either hand and cleared it as progress
   decayed.
3. **Populated conversion.** The map scan converted a dormant generated
   barrel after its neighbors loaded. It preserved the facing and three
   emeralds in slot 5. The scoped area scan and direct single-chest conversion
   also passed. A live vanilla screen blocked conversion until closed, and
   the resulting private claim preserved a custom item component.
4. **Moving carts.** Refresh across restart, replacement decay and private
   break settlement passed. A protected hit released the hitter's private
   claim once and kept the cart. A permitted hit dropped exactly one cart.
5. **Generated End ships.** Frame and chest modes each gave Alice and Bob
   an Elytra from the same generated marker. A protected frame retained its
   source item. The configured backing-block override passed separately.
6. **Locks and names.** Live scenarios verified matching and nonmatching
   fireworks, named-component presence and preservation through deferred
   conversion. Native predicate support also covers nested item collections,
   books, trims, attributes, potions, jukebox songs and villager variants.
   The Java client opened a chest with its gold custom title.
7. **Break options.** Live scenarios verified both private block drop
   modes and preserved the dropped stack's custom component. The
   simulated-player override is covered by the round-four native host fixture.
8. **Team screens and saving.** The simultaneous viewer and forced-crash
   trophy scenarios passed. The migration reader preserved two owners and
   both fixture sections across another restart. This exercised the
   synthetic v1-schema fixture. The original historical DLL did not
   produce an archive in the recorded fixture run. The 64-shard migration
   is covered by a storage test.
9. **Companion.** The Java presentation captures showed the chest, changed
   claim marker, pot decoration, half-height claimed pot and sideways
   shulker lid. The server scenario recorded the opening lid pushing a pig.
   The art-free package uses vanilla geometry with independently authored
   gold/gray claim coloring for chests, barrels and shulkers, plus claim
   particles. The optional authorized release-art package uses the original
   unopened and opened chest, shulker, barrel and archaeology textures,
   the separate broken-pot model and notification sprites.
   Barrels use the native open model and opener-count sound transitions.
   The shulker registers the full reach of its moving lid so movement
   searches can find it from beyond the anchor block.
   The resource pack includes 42 advancement title and description strings.
   The client announced **'X' Marks the Spot** when the first chest opened.
   Original artwork is staged from the release JAR only during authorized
   packaging. No original binary artwork is committed. Two-client visual
   acceptance of the release-art package must be checked in-game.

The scenario package after the entity-tag fix had SHA-256
`669d2ee4da23b9b9f4a2f907ffda62b96ae9d4741b489c8ab0578327e524116f`.
The dormant-map test used pack SHA-256
`a719db542361ad315c4eaf4ced753a139e9538040ba159af915c2c00e00b866e`.
The other round-three server scenarios used the preceding pack with
SHA-256 `ba42937f8dd0b2aedbe3563f840b2f4935b297e60378bda322cba0eb86c2659c`.
The branch merged main at `e45a5da6240dfd3679674f78a33a31fbd35f018a`,
after the round-six train. The subsequent lock and dormant-map scenarios
passed on pack SHA-256
`a15ce6b1055fb63bf60f99046e026d46aa7f18bcb5f29e34d041d0aeae3427cc`
with package SHA-256
`4a4064094356364e942bbf32e428b53a06352d41d82ad86c0b70cb836d733fc4`.
The real-client statistics run used the same pack with the advancement
catalog added to the package, SHA-256
`dff661a619ca975901e65a05ee55b09f58609388d486d37f38703146c5215904`.
The Lootr and SDK tests and the companion suite passed.

### Round four verification (2026-12-07)

- The native lock tests cover presence and absence, exact component maps,
  item counts, nested collections, holder predicates, and malformed
  predicates (including an invalid nested test inside a zero-count
  requirement). Eight focused host tests passed. Exact matching compares
  effective stack components, unordered enchantment maps, and nested
  charged projectiles. Unknown and unsupported values fail closed.
  The round-five Pumpkin change preserves map-decoration entries in saved item
  stacks and normalizes registry identifiers and numeric fields. Its focused
  NBT round-trip test passed. The host now accepts the component in exact
  locks; the regression compares normalized entries, a changed coordinate,
  an invalid registry ID and an empty map. Host integration remains to be run.
  Complete Java registry/codec equivalence for unsupported components
  and dynamic holders is not established.
- The 99 Lootr unit tests passed with the original-assets feature, and the
  168 SDK unit tests passed. The
  live lock, concurrent team-viewer, independent team-provider, and
  custom-trapped chest/barrel scenarios passed. Pot projectile settlement
  and unknown-table repair passed; the original two-sherd stack survives
  normalization and restart without permitting repeat drops for one owner.
  Logs are in `run/lootr-r4/`. The rebuilt host and package also passed
  the live lock scenario in `run/lootr-r5-lock/`.
- `scripts/test-lootr-simulated-break.ps1 -Package <lootr.mmc>` runs the
  actual native package in two isolated host test processes. With
  `break_mode=never`, a protected chest is preserved when
  `enable_fake_player_break=false` and removed when it is true. An
  ordinary empty chest breaks in both cases. Both tests passed.
- The authorized asset pack and companion passed
  `tests/client/lootr-presentation.txt` on the real Java 26.3 client.
  Captures show the original unclaimed and claimed chest/barrel skins,
  sideways shulker and broken-pot appearance, with the menu title, pot
  sound, changed target outline and barrel sound assertions passing.
  Report and images are under `target/client-runs-lootr-art-2/`.
  This verifies one graphical client, not simultaneous graphical
  presentation for two clients. The two-owner protocol tests cover
  ownership isolation separately.
- `tests/client/lootr-cursor-clear.txt` passed on the real client: after
  five gold ingots were deposited, picking up three and administratively
  clearing the claim closed its screen and returned exactly three ingots
  to the hotbar. Reopening showed an empty claim and cursor. The server
  item-count check and client inventory assertions both passed. Report
  and captures are under `target/client-runs-lootr-cursor/`.
- `tests/client/lootr-release-art-extras.txt` passed with
  `MODDEDMC_TESTKIT_SHOW_TOASTS=1`. The inspected captures show the
  release refresh toast with its 15-second countdown, the claimed
  archaeology texture, and the dropped wooden sword after brushing.
  The test also checks that the item preview disappears and that no
  rendering errors occur. Report and captures are under
  `target/client-runs-lootr-art-extras-2/`.

Remaining evidence limits: the historical v1 producer did not write a
saved-data archive and its original package is not present in this
worktree; the migration fixture is explicitly synthetic. The host's
global saved-data limits still constrain large-world persistence.
The release JAR lacks the trophy model's two referenced textures.
Native minecart and item-frame claim behavior is tested, but the original
entity-specific claim renderers are not verified as release-identical. The
round-five companion projects the eight release-configurable item models
onto vanilla models when `vanilla_textures` is enabled, without changing
inventory components; its focused Java regression passed. Graphical
verification remains outstanding. The decay-specific toast has not
been captured separately.

#### Authorized release-art packaging

With permission to use Lootr's release assets, run
`scripts/pack-lootr.ps1 -Authorized -OutDir target/mods`. It stages the
cached Fabric 1.25.42.124 JAR from `cache/corpus/` into an ignored
`target/lootr-release-assets.zip`; pass `-ReleaseJar` for a different
location. The staging script verifies the release ID/version and selects
only the required PNGs, localization files and generated model descriptors.
Normal `pack-mod.ps1 -Crate lootr` continues to work without those assets.
The release JAR does not supply the two textures referenced by its trophy
model, so the trophy retains the port's authored fallback.

#### Client settings

The companion reads `config/lootr-client.properties` when entering a world.
`unopened_particles`, `refresh_particles`, `decay_particles` and
`display_toast` default to `true`. `disable_notifications` and
`vanilla_textures` default to `false`. The latter restores uncolored
vanilla chest, barrel and shulker appearances and suppresses the
claimed marker particle. `maximum_notification_delay` defaults to 600
ticks and accepts `-1` for unlimited. Brush previews use vanilla block
stages and the encoded item stack. An item stack larger than 1800
encoded bytes still shows dust stages.
