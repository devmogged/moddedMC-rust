# Refined Storage — native prototype (2.0.9 baseline)

This Rust mod is based on **Refined Storage 2.0.9** by Refined Mods, official
MIT-licensed source
[`refinedmods/refinedstorage2` at `v2.0.9`](https://github.com/refinedmods/refinedstorage2/tree/v2.0.9),
commit `0dec63affe8147702b020843c22748483ef18c01`. The original license is in
[`LICENSE.md`](LICENSE.md). Content identifiers and the 43 progression JSON
recipes are copied from `refinedstorage-common/src/main/resources/data/refinedstorage/recipe/`
at that exact revision. Fourteen additive `c:` item tags plus a
`refinedstorage:grids` tag for supported variants make the commonly used
ore, glass, redstone, silicon, quartz and ender-pearl ingredients available without another
platform's Forge item tags. The custom block states use stock Java 26.3 vanilla
carriers and models; no original texture binaries are distributed.

**Target:** the newest release, [v3.2.1](https://github.com/refinedmods/refinedstorage2/tree/v3.2.1).
Most behaviour below still follows v2.0.9 and is being moved to v3.2.1. The
earlier v1.12.4 Crafter and Crafter Manager from the old BUJA jar set have been
removed; the Pattern Grid processing editor still writes the v1.12.4
PatternItem encoding until the v3.2.1 pattern format replaces it.

## Implemented gameplay

The registered blocks include `controller`, `cable`, `disk_drive`,
`grid`, `crafting_grid`, `pattern_grid`, `autocrafter`, `external_storage`,
`importer`, `exporter`, `wireless_transmitter`, and four
`1k`/`4k`/`16k`/`64k` Storage Blocks. Network
discovery uses the live loaded-world graph, caps nodes at 4096, rejects multiple
controllers, and never silently connects across unloaded chunks. All connected
digital Disk Drives appear in an accessible stock-client 54-slot Grid menu;
external inventory connections are also listed with component-specific identity.

The **Disk Drive has eight slots**, with source capacities of **1,024 / 4,096 /
16,384 / 65,536 items** per `1k`/`4k`/`16k`/`64k` item disk. A real disk
item can be installed from the player's hand. Ordinary held-item use on a Grid
inserts as many items as available drive capacity, preserving accepted counts.
The Grid lists component-distinct items and requests from digital disks.
Individual disk contents, installed tier, counts, network filters, and crafting
patterns are encoded in the original block entity's named-root NBT, committed
with `World::compare_entity` so concurrent changes fail closed. An ejected disk
retains its contents in the disk item's custom data. A storage part can upgrade
a lower-tier installed disk without losing those contents; the source's custom
`storage_disk_upgrade` crafting serializer still requires host support. Mining
a loaded Disk Drive in survival emits the installed disks with their contents.
Storage Blocks act as directly mounted bounded digital storage cells. Their
resources appear in the same Grid catalogue and can participate in one-block
atomic crafting. They save their contents on every insert/extract and through
restart. On survival mining, a nonempty Storage Block converts its digital
contents into a filled, tier-matched storage disk item, alongside the host's
ordinary empty block drop. A shared custom loot hook is needed to preserve
contents in a single storage-block item without minting a separate disk.

The **Crafting Grid** matrix works like the source ghost slots: clicking a
cell with a held stack records a one-item copy without taking it, and
clicking it empty-handed clears it, so shaped recipes with holes or offsets
are representable. The held stack stays on the cursor while the menu
refreshes. It asks the host's live recipe
enumerator for the ordered vanilla and datapack matches in the same 3×3 grid.
When recipes conflict, the arrow cycles the actual results using the same
choice list as Polymorph. The selected recipe identity survives restart and
recipe-list reordering; if a datapack reload removes it, the live first match
is used. Clicking the displayed result consumes real digital-disk ingredients,
inserts the available item remainders and result, and
commits the entire operation in one drive or Storage Block's NBT
compare-and-update. This is deliberately limited to one storage block entity;
a recipe spread across multiple drives or external inventories is refused until the host
supports a multi-storage commit.

The **Pattern Grid and Autocrafter** provide real, bounded recipe automation.
The Pattern Grid records nine ghost ingredients the same way, lets the player choose among
conflicting live recipes, and encodes the chosen recipe ID, serializer, exact
output components/count and grid into one `refinedstorage:pattern` item's
1,024-byte mod data. An Autocrafter holds up to nine installed Pattern
items and persists independent queues of at most 1,024 requested crafts per Pattern.
The host's live recipe enumeration is checked again on every craft, including
after datapack changes. Successful queued work consumes ingredients and
stores real recipe output/remainders in one Drive or Storage Block CAS. If
storage is unavailable, it leaves the job queued with all items untouched.
The Autocrafter also returns idle Pattern items on explicit menu ejection or
survival break.

### Processing pattern editor

The Pattern Grid also has a processing editor with nine input and nine
output ghost slots; clicking with a held stack copies it with its count.
It writes the v1.12.4 `Version`, `Processing`, `Exact` and
`Input_0..8` / `Output_0..8` fields into the pattern item and rejects
unknown fields, fluid slots and allowed-tag data. Nothing consumes these
patterns yet: the Autocrafter only runs crafting patterns, and a full 9×9
pattern does not fit the 1,024-byte item data limit.

An Autocrafter saves an in-flight flag *before* starting a storage mutation,
so a job interrupted by an uncertain process crash cannot silently replay
and duplicate outputs. Its stock menu exposes a manual abort for these
uncertain jobs. This is a fail-closed recovery mechanism: the cancellation
forfeits any unfinished queued work, and the host still needs a durable
cross-entity journal to finish such jobs automatically and exactly once.

**Importers and exporters** transfer between real vanilla containers and
connected External Storage faces. Their automation uses the new host
`containers::require_transfers()`: each physical source-slot transfer supplies
its **complete current source NBT as an exact preimage**, and re-reads after
every partial destination acceptance. The host returns the real moved count;
a rejected transfer leaves both slots alone. The source-facing inventory
cannot be its own destination. Import filters default to a deny-list and
exporters to an empty allow-list. Each port saves up to nine ghost filters,
redstone requirement, and up to four consumed speed/stack upgrades.
The network's automation tick index reconstructs from loaded block events
after a clean restart.

Each External Storage interface has its own saved stock menu for item
allow/deny filters, highest-first priority, insertion and extraction
permissions, and powered-only operation. A physical inventory exposed through
multiple interfaces appears once in the network catalogue. The automation
router checks both source extraction and destination insertion permissions
before invoking the host transfer. An empty allow-list denies every item, while
an empty deny-list permits every item. Tied priorities use stable coordinates;
an unavailable or unpowered interface is not offered a transfer.

The `wireless_grid` item binds to a specific Controller. A connected
`wireless_transmitter` must have consumed one or more `range_upgrade` items;
the port uses sixteen blocks of three-dimensional reach per upgrade, up to four.
Binding stores the exact controller dimension and coordinates in the held
item's saved data. Remote menu actions revalidate controller ownership,
transmitter connection and player range at click time, including after restart.

## Current boundaries

Processing patterns are encoded but not executed. Fluid input / output
handlers and AllowedTags are unsupported and are rejected fail-closed. The
host still needs an atomic transaction spanning digital disk debit, target
machine insertion, and task checkpoints before processing jobs can safely run.
The Crafting Grid matrix holds ghost copies, whereas the source Crafting Grid
holds real items that it refills from the network. Pattern Grid modes other
than crafting and processing (stonecutter, smithing table) and the crafting
fuzzy mode are missing, as is the Grid sort control.

Source Refined Storage 2.x is a much larger system. In particular, the native
port does not yet implement FE controller energy, fluid disks,
full 3×3 native graphics and advanced filter variants,
wireless item energy usage, recursive autocrafting dependency graphs and CPU scheduling, security
manager, interdimensional network bridges, disk interfaces, constructor/
destructor operations, fuzzy ore normalization or multi-disk transactions.
Physical External Storage currently exposes the outside inventory to the
Grid catalogue, while the safe atomic importer/exporter path operates between
real physical slots. It cannot yet commit a physical↔virtual-disk transfer as
one atomic host transaction.
Wireless range currently uses a fixed per-upgrade distance because source
platform FE, permissions and configuration values are not exposed by the SDK.

Also, **atomic live transfers are not crash durability**. The host's new
transfer operation protects physical slot moves during a running session but
cannot commit a digital disk CAS together with a player's stack debit, item
entity delivery, or another drive's NBT in one durable journal. The digital
Grid item deposit/withdraw and disk ejection paths must be treated as
incomplete under a process kill at the exact crossing. No source data is
fabricated if a recipe or machine callback fails.

The SDK currently exposes item-level `Crafting::remainder(stack)`, not the
recipe-level `getRemainingItems(crafting_grid)` behavior used by Refined
Storage. The current Crafting Grid and Autocrafter preserve the
host-provided item remainder for each occupied cell, including repeated
ingredients, counts and components. Recipe-dependent remainders/byproducts
that depend on the complete input grid remain unsupported until the host
exposes a bounded recipe-grid remainder result. The current SDK also has no
durable multi-block transaction for crafting inputs and outputs spread
across separate storage entities.

## Source and evidence

Upstream 2.0.9 classes consulted include
`ControllerBlockEntity`,
`AbstractDiskDriveBlockEntity`, `ItemStorageDiskItem`, `ItemStorageVariant`,
`AbstractExternalStorageBlockEntity`, `AbstractImporterBlockEntity`,
`AbstractExporterBlockEntity` and `AbstractGridBlockEntity`.
The native Storage Blocks follow `StorageBlockBlockEntity`, but persist
inside their own block entity in lieu of source UUID-indexed storage repository
support from the host.
The exact `ItemStorageVariant` constants are `1k=1024`, `4k=4096`,
`16k=16384` and `64k=65536`. The source progression JSONs are placed
without rewriting their recipe definitions; the 14 fallback `c:` tags are
separate additive compatibility resources.

The crate contains pure tests for unique-controller topology, disk capacity
and component-preserving persistence, content transfer on disk ejection and
upgrade, atomic crafting refusal when inventory is missing/full, malformed
saved NBT, 3×3 ghost patterns, empty allow-list behavior and exact-preimage
host-transfer behavior.
Autocrafter tests cover encoded Pattern identity, queued restart state,
duplicate rejection, real recipe matching, ambiguous conflict prevention,
and fail-closed uncertainty after a crash checkpoint. Processing-pattern
tests cover component identity, unsupported fluids/allowed tags and editor
persistence.
Authored gameplay scenarios pending the prime's exclusive build/runtime gate:
`tests/scenarios/refinedstorage-disk-grid-restart.txt`,
`refinedstorage-crafting-grid-restart.txt`,
`refinedstorage-atomic-external-restart.txt`,
`refinedstorage-drive-break-preserves-disks.txt`,
`refinedstorage-wireless-grid-restart.txt`,
`refinedstorage-storage-block-restart.txt`,
`refinedstorage-external-priority-restart.txt`,
`refinedstorage-autocrafter-restart.txt`,
`refinedstorage-pattern-conflict.txt`,
`refinedstorage-polymorph-selection-restart.txt`,
`refinedstorage-shaped-pattern-gaps.txt`,
`refinedstorage-multiplayer-stale-grid.txt`, and
`refinedstorage-crafting-grid-reload-conflict.txt`,
`refinedstorage-processing-pattern-restart.txt`,
`refinedstorage-crafter-chain-modes.txt`, and
`refinedstorage-crafter-manager-multiplayer-stale.txt`. These scenarios are **not
claimed to pass until executed and reviewed**.

The targeted checks to run only after obtaining the exclusive gate are:

```powershell
cargo test -p refinedstorage --lib
scripts\pack-mod.ps1 -Crate refinedstorage
scripts\scenario.ps1 -Scenario tests\scenarios\refinedstorage-disk-grid-restart.txt -RunDir run\refinedstorage-disk-grid -Fresh
```
