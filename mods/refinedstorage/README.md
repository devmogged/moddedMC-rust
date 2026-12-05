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
removed.

## Implemented gameplay

The registered blocks include `controller`, `cable`, `disk_drive`,
`grid`, `crafting_grid`, `pattern_grid`, `autocrafter`, `external_storage`,
`importer`, `exporter`, `wireless_transmitter`, `autocrafting_monitor`, and four
`1k`/`4k`/`16k`/`64k` and Creative Storage Blocks. Network
discovery uses the live loaded-world graph, caps nodes at 4096, rejects multiple
controllers, and never silently connects across unloaded chunks. It checks the
v3.2.1 directional connection strategy at both ends of every edge: operating
faces do not carry a network connection, a Wireless Transmitter connects only
through its support, a Detector excludes its output face, and Autocrafters can
connect through their fronts to other Autocrafters. Placement points ports
into their clicked support and faces screens towards the player (vertical roll
is not represented by the six-state model). All connected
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
retains its contents in the disk item's custom data. Grid withdrawals and
Drive installation and ejection compare the exact digital storage entity and affected
player inventory slots in one live host transaction. A full inventory or
changed preimage leaves the digital contents untouched. The six v3.2.1
`storage_container_upgrade` recipes are shapeless datapack recipes here, with
the source tiers as one ingredient, and a crafting finisher keeps the disk's
contents and returns the source tier's storage part, as the source does. Mining
a loaded Disk Drive in survival emits the installed disks with their contents.
Storage Blocks act as directly mounted bounded digital storage cells. Their
resources appear in the same Grid catalogue and can participate in one-block
atomic crafting. They save their contents on every insert/extract and through
restart. On survival mining, a nonempty Storage Block converts its digital
contents into a filled, tier-matched storage disk item, alongside the host's
ordinary empty block drop. A shared custom loot hook is needed to preserve
contents in a single storage-block item without minting a separate disk.

Disk Drives and Storage Blocks expose the v3.2.1 digital storage configuration:
independent insertion and extraction priorities, insert/extract access modes,
allow/block lists, fuzzy item matching, overflow voiding and ignore/high/low
redstone operation. The nine filter slots copy the cursor without consuming it.
Slot 50 switches between item ghosts and the fluid alternative for plain
water/lava buckets. A fluid ghost matches its fluid ID and components (or just
its ID in fuzzy mode), never the bucket item. Existing legacy bucket ghosts
retain their previous dual matching until individually edited or cleared.
Typed filters, selector mode and legacy compatibility survive restart and
Configuration Card copying.
Insertion checks the filter, while extraction checks access mode but not the
insertion filter; insert-only resources remain visible. Higher priorities are
visited first in each direction. Overflow voiding is effective only in allow-list
mode for an accepted resource; feedback separates stored and voided quantities.
Direct held-item deposits into a Storage Block commit the held stack and storage
entity together. Grid requests, digital autocrafting and Destructor capacity
simulation use the same routing rules. Configuration survives restart.

The **Crafting Grid** matrix holds real items, as in v3.2.1: players put
their own items into its nine slots, the matrix is saved with the block and
breaking the Grid drops it. It asks the host's live recipe
enumerator for the ordered vanilla and datapack matches in the same 3×3 grid.
When recipes conflict, the arrow cycles the actual results using the same
choice list as Polymorph. The selected recipe identity survives restart and
recipe-list reordering; if a datapack reload removes it, the live first match
is used. Clicking the result crafts one into the player's inventory
(`CraftingGridResultSlot.doTake`): each cell loses one item, a cell's last
item is refilled from the network, and recipe remainders go back into the
cell or to the player. The chest crafts up to a stack of the result, standing
in for the source's shift-click, and the barrier clears the matrix into the
network. A second chest in slot 35 clears to the player's inventory, comparing
each real matrix cell and the destination player slots in one live transaction.
Partial inventory capacity moves only what fits and leaves the rest in its
matrix cell across restart. Each player's view is its own, so a change is accepted only while the
saved matrix still matches that view, and every open view of the Grid shows
the saved matrix again on the next tick.

The **Pattern Grid and Autocrafter** provide real, bounded recipe automation.
The Pattern Grid records nine ghost ingredients the same way, lets the player choose among
conflicting live recipes, and encodes the chosen recipe ID, serializer, exact
output components/count and grid into one `refinedstorage:pattern` item's
1,024-byte mod data. An Autocrafter holds up to nine installed Pattern
items. Its patterns count only while their live recipe still matches, so
datapack changes take effect at the next request.
The crafting editor's slot 35 toggles fuzzy mode, off by default. It persists
in the editor and encoded pattern. For shaped and shapeless recipes, fuzzy
inputs use the live recipe's positioned ingredient alternatives (including
offsets and empty cells) instead of unrelated item tags. Special recipes
retain exact inputs. Fuzzy encoding and resolution refuse a conflict choice
when the host can only describe a different recipe.

Autocrafting follows the v3.2.1 engine (`refinedstorage-autocrafting-api`).
The Grid lists every resource the network's patterns make; one with nothing
stored glints, and clicking it opens the request screen of
`AutocraftingPreviewScreen`. Its amount moves by the source's increments
(±1, ±10, ±64, never below one), Max fills in the most that can be crafted now
(`binarySearchMaxAmount`), and the preview lists each resource as the
calculation met it, with available, to-craft and missing amounts as lore;
missing ones glint. Start is only offered when nothing is missing, and the
source's messages explain why not. The Grid's view type button cycles
`GridViewType` (all, autocraftable, non-autocraftable) per player, and its
sorting buttons cycle the type (quantity, name, registry ID, last modified) and direction (ascending by
default). Name sorting uses a plain custom name, else the item path in title
case, because the server has no client translations. Last-modified sorting
uses the latest persisted player-originated Grid deposit/withdrawal or
direct Storage Block deposit across active digital storage. Each changed
disk records the exact resource identity, player name and Unix time in the
same entity edit as the accepted transfer; an ejected disk retains its history.
History is bounded to fit the native cartridge NBT, and untracked resources
sort at time zero. Item ID sorting uses the live canonical numeric registry IDs
from the host (#500), including native items independently of their carriers.
The choice persists, but numeric IDs are resolved anew for the active registry.
The separate fluid page shares the saved view, sort and direction controls.
Quantity compares mB and last-modified uses exact fluid ID/components and
player-originated bucket exchanges, with history on the owning disk or
Storage Block in the same edit. History uses the same bounded serialization
policy as item history. Fluid ID sorting uses the live canonical fluid registry
query (#999), independently of bucket item IDs; fluid names use
the registry path rather than a client translation. No fluid crafting
patterns are implemented, so the autocraftable-only fluid view is empty. A server
menu cannot see the Ctrl key the source uses to request a stored resource, so
in the autocraftable view a click requests instead of taking items out. As a
shortcut, clicking a pattern in the
Autocrafter requests one craft of its result. Either way the
calculator plans the whole tree up front, crafting missing ingredients from
the network's other patterns, and refuses the request when resources are
missing. The Autocrafting Monitor lists the network's tasks in provider order,
each with its percentage (`TaskImpl.getStatus`'s weighting), state and running
time as lore. The current task, the first unless another is clicked, glints,
and its items show the source's extracting, stored, processing, scheduled and
crafting amounts, glinting with the reason when no machine is found, the
machine rejects the inputs or the Autocrafter is locked. Cancel and Cancel all
return a task's internal storage to the network. The task belongs to the Autocrafter providing the root pattern and
is saved with it. Each tick it extracts its initial resources, runs a
pattern's iterations from its internal storage, and returns outputs,
remainders and leftovers to the network's Drives and Storage Blocks. The red
dye cancels the newest task for that pattern, which returns its internal
storage. A pattern steps when the server tick is a multiple of its providing
Autocrafter's tick rate (10 ticks, down to 2 with four speed upgrades), running
one iteration plus one per upgrade. Using a speed upgrade on an Autocrafter
installs it; its menu lists them in the bottom row and clicking one takes it
back. Held pattern and speed-upgrade installs and menu removals commit the
player slot and Autocrafter entity together. A full inventory refuses removal
without changing the Autocrafter, and a returned pattern retains its recipe.
Like the source, breaking an Autocrafter drops its patterns and upgrades,
and its tasks are lost with it.

### Processing pattern editor

The Pattern Grid also has a processing editor with nine input and nine
output ghost slots; clicking with a held stack copies it with its count.
It writes the v3.2.1 `ProcessingPatternState` shape: nine `ingredients`,
each an `input` with its `allowedAlternativeIds`, and nine `outputs`, and
rejects unknown fields such as fluids. Patterns written in the v1.12.4
named-slot encoding still load, without the old `Exact` flag. A 9×9 pattern
of plain items fits the 1,024-byte item data limit; one whose items carry
many components may not.

The name tag cycles through the filled inputs. The selected input glints and
its item tags replace the catalogue, each shown by a member other than the
input; clicking a tag allows or disallows it, as `AlternativesScreen` does.
Changing an input forgets its alternatives. An ingredient then accepts the
input first and every member of its allowed tags after it, as
`calculateInputsIncludingAlternatives` orders them.

### Stonecutter and smithing table patterns

The Pattern Grid's type button (slot 48, showing the next type) cycles
crafting, processing, stonecutter and smithing table, as `PatternTypeButton`
does. The stonecutter editor takes one ghost input in slot 0 and lists its
stonecutter results in slots 1 to 17; clicking one selects it. The smithing
table editor takes a template, base and addition in slots 0 to 2 and shows
the result in slot 4. Both read the engine's own stonecutter and smithing
table recipes, datapack ones included, through the host. Encoding a blank
Pattern writes `StonecutterPatternState` (input and selected output) or
`SmithingTablePatternState` (template, base and addition) with the result.
An Autocrafter crafts them internally from one of each input, and resolves
them against the current recipes each time, like `PatternResolver`: a
pattern whose recipe no longer gives the saved result does not craft.

An Autocrafter runs processing patterns as v3.2.1 external task patterns. Its
sink is the container faced by the machine-side root of up to eight chained
Autocrafters, following each operating face. Each iteration's inputs go in
through the face touching the root, round robin over the pattern providers.
Patterns, tasks and speed remain with their original providers, while machine
locks and completion notifications delegate to the root. Cyclic, overlong or
unloaded routes refuse physical transfers. Outputs count when they enter the network through an Importer or
from a player using a Grid. A child pattern's outputs are taken out of the
source straight into the task, as the source's `beforeInsert` does, and a root
pattern's outputs are counted once they reach storage.

The Autocrafter's lock mode button cycles the six v3.2.1 lock modes and
glints while locked. A locked Autocrafter refuses iterations as `LOCKED`.
It locks after an accepted iteration until a redstone pulse ends or until
the iteration's outputs arrive, while the container it faces holds anything,
or while the redstone signal is low or high. Lock state is saved with it, as
the source's `lm`, `locked` and `wp` tags. The Autocrafter also supports
ignore, high and low redstone operation, independently of the lock mode and
the network activity derived from Controller energy.

**Importers and exporters** transfer between real vanilla containers and
connected External Storage faces. Their automation uses the new host
`containers::require_transfers()`: each physical source-slot transfer supplies
its **complete current source NBT as an exact preimage**, and re-reads after
every partial destination acceptance. The host returns the real moved count;
a rejected transfer leaves both slots alone. The source-facing inventory
cannot be its own destination. Import filters default to a deny-list and
exporters to an empty allow-list. Importers, exporters and External Storage
save nine positional ghost filter slots, including gaps. Their menus and the
Detector's single filter slot support non-consuming exact-component cursor
copies, replacement and clearing. Legacy compact lists retain their indices.
For native stationary sources admitted by `moddedmc:mixed_item_transfer` v1,
Importers also route into digital Drives and Storage Blocks in insertion
priority order with External Storage. A work operation selects one exact
resource across source slots, respects the source regulator and per-operation
quota, and simulates destination capacity before claiming processing outputs.
The source slot debit, each digital credit, and associated root processing
notification share a durable transaction; non-root processing outputs go
directly to the owning task in a separate exact source/task transaction.
Ticking and virtual source inventories retain the existing external-only
route until the host admits them. Entirely voided digital transfers and atomic
root processing notifications for two physical inventories still require host
support. Rejected journal transactions never fall back to an unguarded debit.
Drive and Storage Block filters preserve their nine individual positions as well.
Each port also saves
ignore/high/low redstone operation, and up to four consumed speed/stack upgrades. The menu
shows the installed stacks and allows their removal; they also drop when
the port is mined. Installation and removal commit the exact inventory and
device edits together, preserving the upgrade's components and refusing
removal when the inventory is full. As in v3.2.1, the item quota is one per operation
(64 with a stack upgrade), with a default nine-tick interval shortened by
two ticks per speed upgrade. Valid prototype rates migrate to the new quota
without changing the installed upgrades.
The Exporter schedules its configured resource filters in slot order by
default, or by the released round-robin and random modes. Round robin persists
its cursor, scans only the remaining suffix and resets on a failed pass.
One successful task consumes one operation's quota, aggregating matching
exact item variants across physical providers in priority order. Fuzzy
selection never changes the transferred item's components. Legacy native
deny-list mode is retained separately; released exporter filters are an
allow-list. Paid Regulator Upgrades retain a configured minimum exact item
amount in an Importer's attached inventory, and cap the Exporter's attached
inventory at its configured target. Up to four regulators are supported;
the first positive matching amount wins. The stock-client menu uses a
non-consuming resource ghost and quantity step controls, with exact held-slot
validation and a 16 FE/t upgrade cost. Slot 5 selects item or fluid ghosts;
the decimal controls in slots 36–41 preserve the displayed amount across
resource changes. A fluid regulator saves its exact fluid identity separately
from the bucket item and normalizes its configured threshold to mB. Paid
installation and recovery preserve the full configuration. Physical fluid
regulation and cross-owner digital transfers remain pending. One paid Autocrafting Upgrade
in an Exporter schedules missing exact resources, respecting the full
regulator deficit rather than the per-tick transfer quota, existing live
tasks, and the largest craftable fallback. An unavailable destination or
rejected physical transfer does not schedule another task. Completed
crafting results stay in digital storage until the atomic digital-to-physical
transfer path is available; existing matching stock prevents repeated
crafting. The upgrade cannot be installed in an Importer or Disk Interface.
The network's automation tick index reconstructs from loaded block events
after a clean restart.

The **Destructor** follows v3.2.1's `BlockBreakDestructorStrategy`: every
`20 - 2 × speed upgrades` ticks it breaks the block it faces with a diamond
pickaxe, enchanted by its silk touch or highest fortune upgrade, but only when
the network can store every drop. Its filter defaults to a deny-list of block
items. With pickup on, it inserts the item entities touching the faced block.
It saves nine independently editable ghost filter slots (including empty slots),
the redstone mode, pickup and four upgrades. Clicking a filter with a cursor
stack copies its exact components without consuming it; an empty cursor clears
the selected slot. Legacy compact filter lists load into their original indices.
Slot 51 selects the fluid ghost factory for a plain filled bucket. A fluid ghost
matches the fluid resource rather than the bucket item. The fluid strategy runs
after block breaking and before item pickup. It accepts only complete liquid
source blocks, stages the full 1000 mB across digital storage in insertion
priority order, and commits the source removal and storage changes together
through the durable mixed-fluid transfer interface. Insufficient total capacity
or a rejected filter leaves the source intact. The transaction is bounded to
eight digital cells; external fluid targets and completely voided transfers
remain unsupported. The fluid filter and storage history survive restart.
The four upgrade slots accept
(four speed, one each of silk touch and fortune I to III), which drop when it is
mined. Its menu removes an upgrade by clicking it, using the same atomic
inventory transfer as the ports. The fortune and silk touch
upgrades are crafted from an enchanted book; as in the v3.2.1 datagen, the silk
touch recipe takes a book without silk touch.

The **Detector** follows `DetectorBlockEntity`: it is powered, giving 15 on every
side, while the network's amount of its one filter item is under, equal to or
above its amount (equal to 0 by default). Using it with an item sets the filter;
its menu cycles the mode and steps the amount by 1, 10 or 64. The fuzzy toggle
(slot 46) counts all component variants of the selected item ID across visible
digital and external storage, including after restart. Without a filter or
a network it is off. Its stock-client carrier is a target block, so redstone dust
connects to it.
Slot 53 selects the alternate fluid ghost factory for plain water/lava
buckets. Fluid thresholds are displayed in buckets and normalized to
mB before comparison; the same numeric threshold is retained when changing
resource type. Fuzzy mode matches fluid ID regardless of components. Only
visible digital fluid storage participates until external fluid integration
is available. Slots 36–41 adjust the displayed amount by 0.1, 0.01 or 0.001
in either direction. The fraction survives restart and resource changes;
item comparisons truncate it, while fluid comparisons use whole mB. The
stock menu does not have the released free-form decimal text field.

Each External Storage interface has its own saved stock menu for item
allow/deny filters, highest-first priority, insertion and extraction
permissions, and ignore/high/low redstone operation. Importers, Exporters and External
Storage also expose a persistent fuzzy-mode toggle (slot 51): matching by
canonical item ID ignores the component patch, but the actual transferred stack
retains its full components. The default is exact matching, including old saves.
A physical inventory exposed through
multiple interfaces appears once in the network catalogue. The automation
router checks both source extraction and destination insertion permissions
before invoking the host transfer. An empty allow-list denies every item, while
an empty deny-list permits every item. Tied priorities use stable coordinates;
an unavailable or unpowered interface is not offered a transfer.

The `wireless_grid` and `wireless_autocrafting_monitor` items bind to a specific
Controller; the monitor opens the Autocrafting Monitor view of that network.
The corresponding `creative_wireless_grid` and `creative_wireless_autocrafting_monitor`
are separate registered items with their own menu names. All four wireless items
have the released single-item stack limit. Ordinary wireless items have their
own persistent FE battery, defaulting to 1000 FE. Opening costs 5 FE, a successful
Grid deposit or withdrawal costs 5 FE, and successful Monitor cancellation costs 5 FE
(including Cancel All once); these costs and capacities use the Fabric TOML
fields. Creative variants have no battery cost. A connected `wireless_transmitter` reaches 16 blocks from its position plus 8 per consumed
`range_upgrade`, up to four, the source's default config. The
`creative_range_upgrade` occupies one of those slots and overrides range to
`Integer.MAX_VALUE`, as in the released range modifier. Both upgrade types
are installed and removed using exact inventory/entity transactions, are
shown in the transmitter's menu, and drop when mined in survival.
Binding stores the exact controller dimension and coordinates in the held
item's saved data. Remote menu actions revalidate controller ownership,
transmitter connection, player range, original physical inventory slot, binding
and per-open token at click time. Rebinding preserves charge and invalidates old
tokens; withdrawal commits the battery debit with the item delivery and digital
storage preimage. The Grid's Deposit from inventory button opens a read-only
selection of the player's physical inventory slots, excluding the opening remote.
Click a stack to deposit it; its exact displayed preimage must still match.
The first accepted transfer commits the battery debit with the stack and storage
preimages; further destinations guard the updated battery without charging again.
A full network or stale selection costs nothing. A wireless Monitor's first cancelled provider commits the
debit with its task changes; other providers commit independently.
An exhausted bound Wireless Autocrafting Monitor in range opens an inactive
view and stays open after its last paid cancellation, hiding the tasks and
disabling cancellation while empty. Menu identity still requires the exact
opening item; actions require positive energy. Exhausted Grids and unbound or
unreachable wireless devices open a read-only empty screen with no network
session or actionable slots. Ordinary devices debit the opening cost up to
their available charge even when inactive, as in the released watcher logic.
The receive-only `refinedstorage:item_energy` v1
service publishes complete stack replacement proposals; consumers need to
resolve this provider. Create Crafts & Additions Tesla and electrum amulet
charging are verified with both ordinary wireless items in #521.
Configured capacities above i32::MAX are retained
internally but cannot be exposed through the current i32 service.

The single-stack Configuration Card copies settings from a device and
applies them only to the same block entity type. It retains exact filter
components and upgrade templates, without copying stored resources, patterns,
tasks or controller charge. Matching upgrades are paid from the applying
player's inventory in a guarded player/entity transaction. Sneak-use in
air clears the card. Autocrafter upgrades retain their complete components
through installation, indexed removal, mining and restart; old count-only
saves migrate to plain speed upgrades. Card tooltips and original models
remain graphical parity work.

Network Cards bind to a Receiver's dimension and block position. A loaded
Transmitter containing a bound card connects separated network components in
the same dimension; discovery works from either side and rejects multiple
controllers. Redstone disables the link without discarding the card, and
replacing a missing Receiver at the saved location restores the connection.
The Configuration Card copies the Transmitter's redstone mode without copying
or replacing its installed card. The topology scenario seeds an installed
card to test connectivity, redstone and restart independently of paid held-item
installation. With the staged-hand CAS fix (#614), the survival scenario also
binds, installs and retrieves the exact card, deposits items across the bridge,
and verifies remote access after restart.
The Transmitter exposes the release's inactive, error and active block states,
recomputed on its scheduled tick from redstone, controller power and live
receiver membership. Old facing-only states remain readable and normalize on
load/tick. The stock models use lapis, redstone and emerald placeholders; the
released artwork and menu layout still need client verification. Scoped
loaded-world access exists, but interdimensional links remain unsupported
until storage participants can be transacted across dimensions (#598, #541).

The Constructor has persistent nine-slot item ghost filters, three scheduling
modes (default, round robin and random), redstone settings, paid speed, stack
and autocrafting upgrades, and Configuration Card support. In drop mode it
dispenses exact digital-storage resources (one item or 64 with a stack
upgrade); a missing craftable resource requests one task through the existing
autocrafting calculator without duplicating an active request. The round-robin
cursor persists across restart. The native item-drop path restores the guarded
cell preimage if spawning fails, but cannot make world entity creation and
storage changes crash-atomic. External sources are refused until their
ownership can be transferred safely. Drop position and triangular velocity
follow the released vanilla dispenser behavior for all six directions, with
an independent deterministic random stream per work tick. Block placement in
an air cell uses the durable playerless placement plan (#542, #1986), consuming
exactly one digital resource even with a stack upgrade. Occupied targets do
not debit storage; unsupported placement plans fail without consuming an item.
The placement and crash scenarios cover repeated placement, restart and all
three transfer journal crash boundaries, including both halves of a door.
The host also supports exact component-bearing barrel and shulker placement.
The Constructor real-client complex placement scenario passed 93/93 steps:
both door halves, blocked placement without debit, and a named barrel with
seven diamonds in slot 5, including restart persistence. All three screenshots
were inspected on engine 5390dc5ea.
Fluid placement and fireworks are still pending. Constructor task results
have separate stock-menu indicators for resource missing, autocrafting started
or already running, and autocrafting missing resources. Only attempted filters
change their last result; unchanged compact filter indices retain it, while
block replacement and restart reset it. The status is refreshed on menu open
and configuration actions. Live updates while the ghost editor stays open
need managed-menu cursor actions (#362); the original sprite placement also
remains a graphical client parity task.

## Current boundaries

The released Wrench recipe and single-stack item are available. Normal use
cycles directional devices through their release direction order using a
state-only compare-and-set, preserving the block entity and checking live
BUILD permission. Non-directional devices remain unchanged. The existing
six-state display carriers omit vertical roll; sneak dismantling and the
original wrench sound remain unimplemented.

The v3.2.1 Storage Monitor registers its released recipe and 4 FE/t
default energy usage. Its exact item ghost, fuzzy display mode and
redstone setting persist and can be copied by Configuration Cards.
Held matching items are deposited into digital network storage. Attack the
displayed face in survival to withdraw a stack, or sneak-attack for one item;
other faces and ordinary mining retain their normal behavior. Successful
attacks play the released pickup sound. The stock menu also provides
single-item and full-stack withdrawal controls.
Transfers preserve exact item components and use guarded player/storage
edits. Item withdrawals insert what fits and drop excess at the player,
using atomic give v4 to debit the owning storage block in the same durable
transaction. The menu title shows the amount at opening or refresh, not the
released block-face rendering. Redstone is checked explicitly even on
creative networks. Slot 47 selects the alternate fluid ghost factory;
plain water/lava buckets can be configured as item or fluid keys. The
typed fluid filter uses the existing exact whole-bucket player/digital
storage transaction, and both extraction buttons withdraw one bucket.
Network-provided empty buckets, fluid overflow drops, arbitrary fluid containers,
and cross-block partial fluid moves remain pending. A second empty-hand use within the released 500 ms
window visits exact matches of the last inserted item or filled bucket,
including equipment slots when the host supports their transactions. The
tracker is player-, dimension- and block-incarnation-specific and is not
saved. Every accepted slot is committed with the destination preimage.
Empty item withdrawal offers an autocrafting request for the exact configured
resource when it is craftable and absent from the network, with the source's
250 ms cooldown after a successful extraction. The request rechecks live
redstone and permissions before starting. External storage transfers and fluid
autocrafting remain unsupported. The dedicated scenarios track the item,
fluid, repeat-insertion, autocrafting and front-face attack behavior.

The host has no multi-stack container transaction, so an iteration is simulated one stack at a
time. Chained Autocrafters route processing to their shared machine and its
lock. Menus identify the head and members, use the head's machine name on
opening, and expose lock controls only at the head or on an independent
Autocrafter. Free-text renaming, client localization and live title updates
remain unsupported. Fluid ingredients and outputs are unsupported
and rejected fail-closed. The view type and implemented sorting choices persist by player UUID
in save-global data (the source uses client configuration). Last-modified
tracking for external storage and cross-entity crafting
transactions remain unsupported. The preview is a flat list, not the source's tree view. The
monitor pages through the current task's items independently of task pages
(36 items per page), and resets the item page when selecting another task.
Open monitors refresh task status every ten ticks. Removed tasks leave their
published slots empty until explicit navigation, so a stale click cannot
select or cancel a replacement task. If the selected task disappears, select
another task explicitly; the stock menu cannot send the source's task-ID packet.
Processing item tooltips name the last machine tried by the pattern, including after restart. The stock menu presents the name as lore rather than drawing a separate machine icon.
The Crafting Grid result is a button, so crafted items go to the inventory
rather than the cursor. Fuzzy metadata and positioned remainders use the
selected recipe identity via `Crafting::match_selected_placement` (#430),
including non-first conflicts. The selected fuzzy pattern is exercised through
encoding, installation, restart and crafting by the real-client scenario.

Source Refined Storage 2.x is a much larger system. In particular, the native
port does not yet implement general fluid automation and container integration,
full 3×3 native graphics and advanced filter variants,
direct cursor-based Grid insertion gestures (the stock deposit selector is supported),
full charging-machine integration, complete security enforcement,
interdimensional network bridges, external Disk Interface transfers, remaining Constructor strategies,
Destructor external fluid targets and fully voided source pickup, fuzzy ore
normalization or multi-disk transactions.
The native Disk Interface uses three input and three output cartridge slots,
with exact item components, paid upgrades, persistent typed item/fluid ghost filters,
redstone, fuzzy matching and direction settings. Configuration Cards copy
settings without copying cartridges. A powered interface advances an already
ready input into the first free output slot, retaining the exact cartridge
and respecting redstone and filters. A pending transfer stays in its input
slot. Digital item and fluid transfers use the durable multi-block entity
comparison in #541. Survival held installation, full-input refusal, exact
upgrade installation and cartridge retrieval pass with the host fix #614. Six protocol scenarios passed on engine tree e6d9a52e2b2c, including exact input/output cartridge and paid upgrade drops on survival mining and ordinary restart. Crash-atomic destruction remains unimplemented.
Digital transfer preparation distinguishes an input that could
transfer from an input blocked by available capacity, filters or access.
Blocked inputs do not starve later ready inputs; extract-mode cartridges
also complete when the known digital network has no allowed resources.
An input with an unknown external inventory remains pending. The stock menu's resource
selector at slot 47 substitutes for the release's right-click alternate
resource factory (the host action does not expose the click button).
Plain water/lava buckets can be configured as item ghosts or fluid ghosts
without consuming the bucket; fuzzy matching ignores fluid components.
Configuration Cards preserve the typed filters, not the editing selector.
Other fluid selection UI remains limited. Paired item and fluid preparation
now stages a lossless cartridge replacement and the target's guarded NBT
edit for the accepted partial amount, then commits both participants atomically.
The bucket exchange continues to require the full bucket amount. A zero
capacity target permits a later ready input to proceed; a target that can
accept even a partial quota transfers that quantity. Item round-trip and partial
fluid scenarios preserve exact quantities across restart. The transfer crash
scenario verifies all three journal injection points and idempotent recovery
with the standard runner's transfer boundary allowlist (#1728). The real-client
disk-interface-transfer scenario verifies survival installation, output slot,
retrieval after restart and component conservation using the stock menu.
Fluid Storage Disks and Blocks use the released 64B, 256B, 1024B, 4096B
and creative tiers. The eight drive slots are shared with item disks, but
their quantities, capacities and resource identities are separate. Native
fluid amounts are in mB. The stock wired, crafting and wireless Grids offer a separate fluid page:
using it with a plain vanilla water or lava bucket deposits 1000 mB, and
clicking a listed fluid exchanges a plain empty bucket in the player's
inventory for the corresponding filled bucket. A stacked empty bucket
requires a free inventory slot. A full bucket can span multiple drives and
storage blocks in priority order. All participating cells (up to eight)
and the exact player inventory edits commit in one durable transaction
using the player-aware multi-cell CAS from #541. Insufficient aggregate
capacity or stock, or an operation requiring more than eight cells, leaves
all participants unchanged. Player data persistence must be enabled.
Other fluids' exact identifiers and component data are retained in
storage, but their containers,
external fluid providers, additional fluid container types and graphics remain pending.
Wireless deposit selection exchanges a supported filled bucket when the
network has fluid capacity; wireless extraction uses the same whole-bucket
operation. The exact remote slot, bucket edits and all storage owners are committed
together, including the source's configured insert/extract FE cost. Opening
the fluid page and returning to items do not charge a second opening fee.
Every fluid action rechecks the binding, dimension, range, permissions and
remote nonce, including offhand access and creative remotes.
The Crafting Grid reserves catalogue slot 34 for its fluid page (34 item
entries per page). Returning restores the saved physical matrix and recipe
result; held-bucket deposits use the same wired transaction as the Grid.
The v3.2.1 Security Card and Fallback Security Card have their released
recipes, single-stack defaults, and six editable permissions (insert,
extract, autocrafting, open, build, security). Unset permissions default to
allowed. Normal cards bind to the user's UUID on first use and can be
rebound to another loaded player in the current dimension; fallback cards
have no player binding. Each menu edit compares the exact physical inventory
slot and saved card components. Sneak-use clears permissions but retains the
binding and unrelated components. The Security Manager stores 18 player cards
and one fallback, with the actual placer's UUID and redstone mode persisted.
Active managers use player decisions before fallback decisions, deny overriding
allow within each tier, and deny if neither tier makes a decision. Grid access,
insertion, extraction, autocrafting actions and configuration access recheck
the live policy. Card installation and retrieval use exact inventory and block
preimages. Configuration Cards copy redstone mode, not ownership or card contents.
The released BUILD permission uses the generic pre-mutation host veto (#540).
Placement consults every adjacent native provider, including nonconnecting
faces; destruction checks the existing block's network. The manager's
own provider allows its placer, not all other providers on that network.
The port refuses an unavailable adjacent snapshot rather than assuming
permission. The two-player BUILD scenario passed fresh and after restart on
engine eb9e79095841, including denied survival/creative destruction, the
manager-specific owner override, and placement after manager removal. Operator
bypass still needs #43; the port is not yet complete network security. The host's
immediate-use callback does not identify the hand, so two identical held cards
are refused rather than risk editing the wrong one.
The Constructor uses the host's journaled playerless placement plans for
supported blocks, including paired doors. Unsupported callbacks fail closed;
external storage remains pending.
The Destructor breaks through the host's `destroyBlock`, so it
shows break particles that the source's `removeBlock` does not, and it runs no
`playerWillDestroy` or break permission check for its fake player.
Physical External Storage currently exposes the outside inventory to the
Grid catalogue, while the safe atomic importer/exporter path operates between
real physical slots. It cannot yet commit a physical↔virtual-disk transfer as
one atomic host transaction.
Wireless range reads `[wirelessTransmitter].baseRange` and
`[upgrade].rangeUpgradeRange` from the released Fabric TOML format at
`config/refinedstorage/refinedstorage.toml` on startup (defaults 16 and 8).
Other unrelated source configuration fields are not applied. Invalid range settings
log a warning and use defaults; combined range is capped at the creative
range limit rather than overflowing a signed integer.

The regular Controller implements the released Fabric receive-only energy
capability when the Create stationary-energy service is already registered.
Its saved `stored` and `capacity` long fields are guarded by an exact entity
comparison, simulation never mutates them, and `[controller].energyCapacity`
in the same TOML file defaults to 1000. The stationary-energy routing quote
identifies the buffer by its block position and slot zero on every face, so
composite wire graphs count its remaining capacity only once. Standalone loading does not require
Create. The uncoloured Creative Controller is a distinct controller block,
with infinite internal energy and no public FE capability. Both Controller
types have a read-only energy display instead of exposing a wired Grid;
wireless Grid binding still works through either type. The display is a stock
menu snapshot, not the source's live graphical energy bar. Loaded regular
Controller networks consume the released default per-device and installed
disk, pattern and upgrade energy costs each tick. The corresponding Fabric
TOML cost fields and `requireEnergy` (default `true`) are supported. Finite
networks omit unaffordable devices from the usable graph, reject unpowered
Grid and wireless interactions (including stale menus), and retain their
stored FE across restart. Creative Controllers supply infinite energy; the
non-energy gameplay scenarios use them so they do not depend on an FE source.
Near depletion the native implementation allocates the current balance in
coordinate order rather than reproducing Java's per-node tick order and
20-tick activeness hysteresis. Both Controller blocks publish the released
`energy_type` states (off below 1%, nearly off from 1%, nearly on from 30%,
on from 40%), updated once per second with the current topology. The legacy
directional state IDs remain registered and normalize without changing charge.
Stock clients use distinct vanilla placeholder models for these states.
Controller item energy on mining/placement, original artwork and exact
activeness timing remain unimplemented.

Also, **atomic live transfers are not crash durability**. The host's new
transfer operation protects physical slot moves during a running session.
The player inventory transaction protects digital Grid deposits and withdrawals,
including child-task output interception, Drive installation and ejections,
and Autocrafter pattern and upgrade installation and removal
during a running session. Deposits spanning multiple entities are a sequence
of individually atomic transfers; root-task output bookkeeping follows the
accepted storage writes. No host API commits these paths or multi-drive
updates in one durable journal. All remain incomplete under a process kill
at the exact crossing. No source data is
fabricated if a recipe or machine callback fails.

The Crafting Grid and Autocrafter use `Crafting::match_placement` (#942)
for the host's first matching recipe, preserving positioned recipe-dependent
remainders/byproducts, their components, counts and repeated ingredients.
Book cloning retains the original in its matrix cell and returns a copy
with the incremented generation. For other conflict choices the port still
uses item-level remainders until it integrates the available exact selected-recipe
placement lookup (#430); it never applies another recipe's metadata.
The current SDK also has no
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
`16k=16384` and `64k=65536`. Creative disks and blocks have no finite
tier capacity (per-resource counts use the saved signed-long representation).
The native bounded component-record and cartridge NBT limits still apply.
The Grid aggregates stored counts directly rather than expanding them into
synthetic stacks. The source progression JSONs are placed
without rewriting their recipe definitions; the 14 fallback `c:` tags are
separate additive compatibility resources.

The crate contains pure tests for unique-controller topology, disk capacity
and component-preserving persistence, content transfer on disk ejection and
upgrade, atomic crafting refusal when inventory is missing/full, malformed
saved NBT, 3×3 ghost patterns, empty allow-list behavior and exact-preimage
host-transfer behavior.
Autocrafter tests cover encoded Pattern identity, saved tasks, duplicate
rejection, real recipe matching and ambiguous conflict prevention. Engine
tests cover recursive plans, cycle detection, external iterations sent to a
sink and intercepted child outputs. Processing-pattern
tests cover the v3.2.1 and v1.12.4 encodings, unsupported fields and editor
persistence of alternatives.
All twenty-seven `tests/scenarios/refinedstorage-*.txt` scenarios pass on the
`pack` profile server (2026-11-30): disk grid, crafting grid restart,
datapack reload and multiplayer matrix, atomic external transfer, drive break, wireless grid,
storage block, external priority, autocrafter restart, recursive
autocrafting, processing autocrafting, processing alternatives, lock mode, request screen, autocrafting monitor, destructor, detector, disk upgrade,
pattern conflict, port upgrade drops, grid sorting, autocrafter speed, pattern types,
Polymorph selection, shaped pattern gaps and multiplayer stale grid. The
additional directional-network and chained-autocrafter scenarios verify
controller isolation and machine-side locking, respectively, across restart.
They
use fixed waits, so run them on the `pack` build, not a debug server:

```powershell
cargo test -p refinedstorage --lib
scripts\pack-mod.ps1 -Crate refinedstorage
scripts\scenario.ps1 tests\scenarios\refinedstorage-shaped-pattern-gaps.txt
```
