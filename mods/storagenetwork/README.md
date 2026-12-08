# Simple Storage Network — native port

This in-progress drop-in mod targets **Simple Storage Network 26.1.2-1.13.2** on the Minecraft Java
26.3 companion client. The upstream source of truth is
[`Lothrazar/Storage-Network`, `trunk/26.1.2`](https://github.com/Lothrazar/Storage-Network/tree/trunk/26.1.2),
in particular `SsnRegistry.java`, `NetworkModuleDefault.java`, `TileCableWithFacing.java`,
`CapabilityConnectableDefault.java`, `CapabilityImportExportDefault.java`, and `ItemRemote.java`.
The `resources/data/storagenetwork/recipe/` folder contains all 31 upstream recipe JSON files,
and `loot_table/blocks/` contains the 16 original block loot tables.
Reference source: `2eef5d842cacbe04b0765331bd3a83b6a5ae4dc9`; the latest release was
rechecked on Modrinth on 2026-12-05. Current integration and remaining parity work are tracked in #47.

## Implemented

The native registry includes all 16 upstream blocks and the 14 independently registered items.
Each block also has its matching block item. The release retains an unused Controller translation.
Its optional Network Guide Book recipe returns a Patchouli guide book tagged `storagenetwork:network_book`.
The native registry has no separate Controller or guide book ID.

The Java 26.3 release-art scenario passed all 54 steps with the pinned release JAR supplied
locally. It checked the nine network block models and the remote, upgrade and cable artwork.
Survival bot checks passed cable waterlogging and restart, double-chest deduplication and
restart, import and export, and collector pickup with saved remote binding. These checks used
the package at `DCEB4B371365A7DE5DB5D31B00A4F051786ECB42B903A152CE9EF11A04BDC458`
and the shared pack server at `E63A61069BAC12BC9F4C8987A7D6D0DBAB3A96ED818613D64FB709893B43B21E`.
The inherited furnace and Crafter crash fixtures have not yet triggered their expected
termination. Requester durability is tracked in #2043.
All seven cable families define the four-pixel collision center and six optional arms from
`ShapeBuilder`, at most one inventory connection, and waterlogging (512 reachable unblocked
states per family). Connections recompute on placement, neighbor changes and load; the selected
inventory direction is persisted in the logical state and retained while its chunk is unloaded.
Automation uses that same direction and will not silently reroute when the selected inventory
is unavailable. The 448 generated static models flatten the released multipart geometry and
use textures from a locally supplied release JAR. The facade and blocked-arm states remain outstanding.
Request tables and inventory
terminals show a paged component-aware inventory catalogue. Left-click withdraws a stack to the
cursor, right-click withdraws half the available amount up to half a stack, and the drop key on
a catalogue sample withdraws one. Shift-click delivers to the inventory and drops only overflow.
Each exact source slot and its delivery share a journal decision, including components and count. The menu provides the
original Amount, Name, and Mod sort modes and direction toggle. Sneak-clicking a request terminal
with a held stack attempts a deposit, preserving the accepted remainder. Inventory, crafting, and
expanded remotes can be bound to a root and use the same stock catalogue from any loaded location
in that dimension. All six bindable tools have a maximum stack size of one. Rebinding preserves
existing tool data and rejects malformed data; collector, picker and builder no longer open the
inventory remote's menu. The collector remote routes ordinary pickups to its bound same-dimension
network, using the host's durable ground-to-slot transaction for every accepted portion. It
preserves components, honors link filters and priority, and leaves unaccepted items available
for ordinary pickup. Selected-hand precedence and the saved enabled flag are supported; the
Delete toggles the first bound remote in the carried inventory and preserves
its state across restart. Curios/ender-chest discovery and cross-dimension
pickup remain outstanding. Bind a Picker Remote to a root, then use it on a block to request
a stack of that block's item, or sneak-use for one item. The network can be in
any loaded dimension of the save. Delivery goes to the inventory and overflow
drops beside the player. Bind a Builder Remote to a root, left-click a block
to copy its state, and right-click a block face to build in the adjacent air
or liquid cell. A same-dimension native inventory supplies the matching item.
Placement and payment share one journal decision, including initialization of
an empty barrel or shulker box.

Network discovery traverses loaded adjacent network nodes, rejects a missing or ambiguous root,
and caps the graph at 4,096 nodes. It only exposes inventories reachable through explicit link
cables; one external inventory is counted once even when multiple links touch it, including
opposite halves of a vanilla double chest. This includes the copper-chest oxidation
and wax variants supported by Minecraft Java 26.3. A shared double chest is addressed through a
single canonical half so import/export cables cannot transfer between its own two views;
the highest-priority link wins when duplicate links have different filters. Link and import
filters default to deny lists and export filters default to empty allow lists. Players can
right-click with an item to add a ghost filter or sneak-right-click to remove one, then open a
vanilla menu to toggle allow/deny or component matching, clear filters, or remove individual ghost
items. There are 18 ghost slots and their saved counts provide stock thresholds. Stock quotas
count all same-ID variants when component matching is off and only the exact component variant
when it is on. Link, import and export cables can be set to require adjacent redstone power;
cable priorities select the
first storage connection offered a request or deposit. Filter state is saved within the cable
block entity through version-independent, exact NBT compare-and-update, preserving unrelated
fields and backward-compatible defaults.

Import/export cables use `moddedmc:containers` v1 against adjacent vanilla inventories. The
vanilla-compatible 30-tick default operation interval and default transfer rate of four items are
based on upstream `ConfigRegistry` and `CapabilityImportExportDefault`. The host's
`containers::require_transfers()` performs a live atomic slot move using the complete source
slot NBT as its preimage, with fresh NBT after each partial target-slot insertion. A rejected
host transfer returns zero without extracting anything, so there is no transfer rollback path.
Every subsequent target is also rechecked against the original item identity: a hopper replacing
the source slot between linked destinations cannot route a different component variant under
the old stack's filter permission.
An upgrade rack persists four upgrades per import/export cable. `single_upgrade` limits transfers
to one, `stack_upgrade` permits a full stack, and `speed_upgrade` / `slow_upgrade` adjust the
interval, with source-matching precedence. A rotating 128-port work budget and per-port due times
prevent starvation when many cables are loaded. All due cables in the same graph reuse one scan.
Import, filtered import, export and processing cables also accept the released Chunkload Upgrade.
One ticking lease per upgraded cable retains its own chunk without a player. A save-global index
records dimension and position for cold-start restoration; the loaded cable's actual persisted
policy validates that hint and releases it on upgrade removal or replacement. Removing one of
several installed chunkload upgrades retains the lease while another remains. This restores
ordinary clean saves; the cable entity and bootstrap index are not one crash-atomic write.
Stock upgrade maintains a destination target count on export or source reserve on import.
The OP upgrade optionally gates transfers on total linked-network count with less-than,
equal or greater-than comparison. VOID upgrades are recognized but leave unaccepted items
in their source inventory until the host exposes an atomic consume/discard operation.
Cable redstone, priority and OP conditions have stock-menu controls and survive restart.
The `moddedmc:item_input` ABI also accepts simulated and actual one-item hopper/dropper deposits
at the root and terminals, then routes them into linked inventories without bouncing back into
the offering hopper.

The root exposes a dynamic comparator signal matching the release: empty storage yields zero;
otherwise the signal is one plus fourteen times the occupied-slot fraction, rounded down.
Linked inventories are deduplicated and ghost filters do not hide their occupied slots.
Network mutations and topology changes invalidate the signal; a 200-tick refresh also detects
direct vanilla inventory edits. The notification index is rebuilt on chunk load and restart.

A processing cable stores separate ingredient/output ghost lists, a pending cycle count,
input/output machine sides, an active flag, a stage index, partial progress and an exact-stack
escrow. A source-slot debit and escrow write use the host's durable mixed-item transaction;
destination insertion, escrow clearing and stage progress use a second transaction. A crash
before the first decision leaves the source unchanged; after it, recovery completes the exact
source/escrow or destination/progress decision. This prevents replaying a source debit. The
cable waits for real machine output and moves only that output back into linked storage. The collector
is a source-faithful one-way inventory-insertion interface for hoppers and droppers: it
does not vacuum dropped item entities. The loaded-world automation index rebuilds from
block events after restart.

Processing checkpoint loads now reject out-of-range recipe-stage indices, already-complete
progress counters, invalid machine faces, and importing stages without a configured input
or output. Escrow item identity, count, source inventory and face, and active stage are checked when
loading the cable. Saved filter booleans are decoded strictly as canonical NBT 0/1 bytes so
malformed flags cannot silently change cable policy.

The processing cable also has a 3x3 Crafter-feeder mode. Toggle the mode in its menu, then
right-click with one ingredient per occupied cell in row-major order; use Skip for shaped
recipe holes. The result preview and validity check use Minecraft's live built-in/datapack
recipe matcher. Queue or enable continuous mode to fill the adjacent vanilla Crafter's exact
nine inventory slots from linked storage, including patterns spread across multiple chests.
Unexpected items, occupied empty cells, overfilled slots, or non-Crafter targets fail closed.
The target must expose its nine-slot inventory through the containers ABI; disabled Crafter
slots that a pattern needs simply remain unfilled.
The feeder does not synthesize results or pulse redstone: vanilla Crafter redstone behavior
performs the craft and ejects its result to its normal adjacent output inventory. Link that
output inventory separately if crafted results should return to the network. Recipe edits
remain locked while the Crafter contains staged ingredients, including after a restart where
the saved in-flight marker must be reconstructed from the live nine slots. Each occupied
pattern cell stores one concrete ingredient stack; the engine validates that choice against
the actual recipe/tag rules. Slot transfers are individually atomic, but the nine transfers
and the cable's in-flight marker are not one cross-block crash transaction.

Once a machine has received any ingredient, recipe requirements and input/output faces
are locked until the cycle completes. This preserves the persisted stage cursor and
prevents an edit from attempting to stage the same ingredients again. Switching off
continuous processing completes an already in-flight cycle before stopping.

## Current limitations and host dependencies

All block and special-item identifiers are registered, but many source-specific behaviors are
still unimplemented: virtual 3×3 remote crafting and direct recipe-output delivery, full
inventory/expanded terminal UI, remote player GUI crafting, receiver chunkloading tickets,
cross-dimension Builder Remote access, Builder Remote placement of other blocks with block
entities, network exchange/cradle adapters and
cross-dimension receiver, full search/JEI
query semantics, item rotation and cosmetics. Ordinary processing draws each required item
from one matching source slot per tick. Virtual crafting that consumes multiple linked storage
slots and publishes a result as one durable operation still needs a multi-slot host contract. The
drawer supports a saved item imprint, held-stack deposit, and network amount display; withdrawal
controls remain fail-closed until #2043 provides durable cursor or player-inventory delivery.
The 30 registered block/item inventory models and nine non-cable block models refer to
assets in the pinned release JAR. Set MODDEDMC_ASSET_JARS to that local JAR so the host can
load the original models and textures. Cable world models are generated from the release's
multipart geometry. The original custom menu layout remains pending.

The recovered prototype referenced `withdraw_drop_durable`, which is absent from the current
SDK. Requester and Drawer withdrawals currently reject without changing storage; #2043 tracks
the required durable native slot debit and cursor or player inventory credit. The original
`RequestMessage` sends ordinary clicks to the cursor and shift clicks to the player inventory.
The Crafter feeder's nine slot transfers and its in-flight marker are not one combined
transaction. Recovery reconstructs progress from the exact live Crafter slots, so committed
ingredient transfers are not replayed. tests/scenarios/storagenetwork-crafter-feeder-crash.txt
is intended to verify two injected process terminations and a repeated cold restart; execution
is pending the #47 integration gate. Atomic excess-item disposal and direct player delivery also
need host transaction contracts. Ordinary processing escrow uses the mixed-item journal, but
its new Storage Network crash scenario and current-main runtime acceptance are tracked in #47.

Graph discovery is on demand against loaded chunks and does not force chunks into memory.
Unsaved source attachment changes are rediscovered on the next graph traversal; attached
inventory identity is not a persisted incarnation. Default filters are readable before any
configuration is saved.

## Validation

Ordinary processing escrow is implemented with `moddedmc:mixed_item_transfer` and has unit
coverage for persisted escrow identity and the two-step machine cycle. The new
`tests/scenarios/storagenetwork-processing-mixed-crash.txt` injects process termination after
the source debit and destination insertion, then repeats a clean cold start before smelting and
asserts the source count, machine input and progress cursor again. This source-only slice has not
yet passed its changed-package check or runtime on the integration branch. See #47 for current evidence.
`tests/client/storagenetwork-processing-menu.txt` covers real-client recipe configuration,
queue display and the resulting furnace transfer; it is also pending execution.
The focused regression also checks partial escrow delivery preserves item components and advances
only by the count accepted. No runtime or client pass is claimed for these new processing checks.

Chunkload upgrade: the changed-package gate selected only Storage Network and passed formatting,
strict Clippy, 71/71 unit tests and doc tests. The dedicated server scenario
`tests/scenarios/storagenetwork-chunkload-restart.txt` passed after correcting its last console
acknowledgement race. With no nearby player or vanilla forced chunk, the cable imported eight
diamonds, restored its lease before any player rejoined after restart, and imported four more.
After a menu removal and subsequent cable replacement the chunk unloaded and stayed unloaded
through a further restart. Server package SHA-256
`FFAB59F5C9716AE0E8B05D9931D45B901AE0161B9ABC6B99519837FE46462406`.
The real-client fixture `tests/client/storagenetwork-chunkload-restart.txt` passed 78/78 steps
after changing its custom item assertion from the vanilla carrier ID to the visible tooltip and
correcting the display name to the released "Chunkload Upgrade". Actual survival right-click
consumed one item; screenshots showed the upgrade in the rack before and after restart, then
the empty rack and the returned upgrade in the hotbar. The report also observed one returned
carrier stack in slot 81. The unattended network imported eight then twelve diamonds, and
released its chunk after the menu removal. All three screenshots inspected. Client package
SHA-256 `B4E579EDAB3585DA9B8952BCB11925C004EA0FE47800AFA166E90667F6BE0D65`;
engine 5390dc5e, SHA-256
`A1FE7AB706AC6E01B16D93263F7986A1E2CAC99B2B9E659FA4B5E7373F7351D1`.
Reports: `cache/w7-ssn-chunkload-server-v2.log` and
`cache/w7-ssn-chunkload-client-v2.json`. Current-main validation, receiver tickets and
cross-save crash-atomic upgrade installation/removal remain outstanding.

Root comparator: 69/69 crate tests, strict Clippy and release packaging passed.
Package SHA-256 `2CD0D60E57EDD064A0FAD282E3A1EDE91A5FD9EF97B86605E43DD12C83307748`.
The server fixture `tests/scenarios/storagenetwork-root-comparator.txt` passed all
checks in `run/w7-ssn-root-comparator-v2/scenario.log`, including signal 0/1/2/1,
restart and disconnect to zero. The first fixture left extra gold in the import barrel;
the corrected fixture imports exactly four items and asserts delivery before adding storage.
The real-client fixture `tests/client/storagenetwork-root-comparator.txt` passed 54/54
steps on the diagnostic 5390dc5e server. Report:
`cache/w7-ssn-root-comparator-client-v1.json`. All three screenshots inspected (empty,
powered, disconnected); the lamp and comparator visually switch off/on/off.

The endpoint cable slice passed 68/68 crate tests and the model generator's 448-file
`--check`. The rebuilt package SHA-256 is
`C63E72BF56CEA14FCE1597F0D85235D7BDF997E159597D365F1BBD89CE59DB40`.
The server scenario `tests/scenarios/storagenetwork-endpoint-cables.txt` passed every
assertion in `run/w7-ssn-endpoint-cables-v3/scenario.log`: selected attachment retained
while another inventory was available, exact item totals 13, 18 and 22 after attachment
changes and cold restart. The initial v1 failure was an out-of-order registration log
assertion; the corrected v2 also passed before the selection-authority change.
The real companion scenario `tests/client/storagenetwork-endpoint-cables.txt` passed
62/62 steps on the final package, including eight exact model IDs, center/corner pick
tests, inventory-arm reselection, waterlogging and restart, and no render errors.
Report: `cache/w7-ssn-endpoint-cables-client-v3.json`. All three screenshots inspected
under `cache/client-runs/b7bc114f60498027f68a3788c72223c5/run-000001a24584583b-af2319108f0641cca4a8e8be6704ffaf/client/screenshots`:
distinct released cable colors, replacement barrel on the opposite side, and the
restored geometry. The first graphical run passed eight model assertions but flowing
water moved the camera player; the waterlogging fixture was enclosed for the retry.
The intervening v2 run was blocked by the graphical slot. The server remains the
diagnostic 5390dc5e artifact identified below, so current-main acceptance is pending.

The original-art slice compiled and passed 67/67 library tests (the workspace library test
command also passed). The release package SHA-256 was
`49B2F89E3469D9520B83491213E3F19B495F0EB212E0B657216F291B9C299D7C`.
The new `tests/client/storagenetwork-release-art.txt` covers the nine world models and the
remote/upgrade/cable inventory artwork. Its first run joined the isolated client but failed
before model assertions because the camera was teleported above the floor and fell to Y=150.
The corrected floor-level camera run was blocked by the occupied graphical slot. Reports:
`cache/w7-ssn-release-art-client.json` and `cache/w7-ssn-release-art-client-v2.json`. The
diagnostic server was a copied, hash-verified artifact from the matching engine/host base,
engine gitlink `5390dc5ea8eb3505b17bc058378adce707d8748c`, SHA-256
`A1FE7AB706AC6E01B16D93263F7986A1E2CAC99B2B9E659FA4B5E7373F7351D1`
(provenance: #2050 real-client acceptance comment). No new screenshot acceptance is claimed.

Catalogue refreshes now check the original entry-point incarnation before applying sort,
direction or pagination controls. A removed and replaced root cannot authorize a stale menu
to read the replacement network. The real-client regression
`tests/client/storagenetwork-stale-catalogue.txt` passed 55/55 steps: an open remote retained
18 emeralds after replacement, both sort controls refused to refresh it, and an explicit
reopen displayed seven diamonds without changing the barrel contents. Both catalogue
screenshots were inspected. Report: `cache/w7-ssn-stale-catalogue-v1.json`; package SHA-256
`6938B7E795566767787F80306BE5ECEE90107928DD9282774CDA34228DBE5547`.
All 69 crate tests and strict crate Clippy passed. This used the same diagnostic engine
5390dc5e above, not current-main acceptance; the fixture exercises sorting and direction,
while pagination uses the same guard. Durable item withdrawal remains dependent on #2043.

The crate includes pure unit tests for topology, ambiguous roots, size limits, NBT identity and
component preservation, sort modes, allow/deny filters, partial deposits, denied transfers, and
4-item import/export conservation, upgrade persistence, and hopper self-transfer protection.
New pure tests cover redstone and NBT restart compatibility, operation comparisons,
stock quotas with component matching toggled, fail-closed void excess, process stages,
exact-preimage partial slot transfers, cable priority, double-chest deduplication,
strict persisted policy/stage validation, source-slot replacement across filtered
destinations, positional Crafter slot filling across linked containers, shaped 3x3 pattern
validation plus cursor/in-flight restart persistence, safe processing recipe edits, and
continuous-mode shutdown during a queued cycle.
The following dedicated scenario fixtures cover real blocks:

`tests/scenarios/storagenetwork-request-restart.txt`,
`storagenetwork-disconnect.txt`, `storagenetwork-import-export.txt`,
`storagenetwork-export-filter.txt`, `storagenetwork-remote.txt`,
`storagenetwork-sort-controls.txt`, `storagenetwork-upgrades-restart.txt`,
`storagenetwork-hopper-input.txt`, `storagenetwork-redstone-link-restart.txt`,
`storagenetwork-stock-export-restart.txt`,
`storagenetwork-stock-import-components.txt`,
`storagenetwork-processing-furnace-restart.txt`,
`storagenetwork-processing-mixed-crash.txt`,
`storagenetwork-processing-inflight-edit-restart.txt`,
`storagenetwork-processing-stop-restart.txt`,
`storagenetwork-multiplayer-stale-request-restart.txt`,
`storagenetwork-double-chest-multilink-restart.txt`,
`storagenetwork-copper-double-chest-restart.txt`,
`storagenetwork-collector-restart.txt`, `storagenetwork-cable-recipe.txt`, and
`storagenetwork-collector-remote.txt`, `storagenetwork-crafter-feeder.txt`, and
`storagenetwork-crafter-feeder-crash.txt`.
The real-client `storagenetwork-processing-menu.txt` fixture checks ordinary recipe setup and
the visible processing menu; its first execution remains pending the shared gate.

With the collector implementation, 67/67 unit tests passed. Against the older local engine
identified below, `run/w7-ssn-collector-remote-v3/scenario.log` verified full pickup, exact
custom components, persisted binding after restart, a two-item partial deposit and three-item
player remainder, a full network and missing root. The tested package SHA-256 was
`696CC60CDC97EA6775A988CFB940BB9DCFE1DA1D45DFDA28FFB348413AFBEE3F`.
These are diagnostic results, not current-main acceptance. The collector graphical scenario
`tests/client/storagenetwork-collector-remote.txt` subsequently passed 58/58 steps with
`save-player-data=true`, including actual right-click binding, component-bearing pickup,
restart persistence, missing-root fallback and no render errors. The earlier failure with
player saving disabled was correct fail-closed behavior of the durable snapshot interface.
Report: `cache/w7-ssn-collector-client-persist2.json`; both screenshots inspected in
`cache/client-runs/f3a1b5a4ce5ec296de02fa4a1b374414/run-000001a24530518f-933adf35f167444784e46ec493448ac3/client/screenshots`.
The collector now plays the release's private pickup sound after a complete ground-stack
transfer (volume 0.2, pitch 1.0). The updated graphical scenario passed 59/59 steps,
including the sound assertion, against the same diagnostic engine. Report:
`cache/w7-ssn-collector-sound-client.json`; package SHA-256
`441DBD620779BD6D68B1EDA04A262D94F873B44EF5A215598D151C994720768C`.

The recovered port and remote binding changes passed 65/65 crate library tests after rebasing
onto `c67dc8e3a`. A diagnostic run against W7's older local engine binary initially rejected
registration: the SDK supports one placement callback per mod. The shared dispatcher fixes this.
The rebuilt package (`BF22E8C9A93E2D399E2DA6FE151F2D84CD6F63E70FD4322DC7030FBB79BC829B`)
passed every assertion in `storagenetwork-base-cable.txt`, including survival waterlogging and
restart, against engine binary SHA-256
`1AA2C883537E3697FBCDAA49F0E190923630D173743424C90ED8B1EDA15291DC`.
Logs: `run/w7-ssn-base-a15e/scenario.log` (before), `run/w7-ssn-base-dispatch/scenario.log` (after).
After the client slot became available, a graphical run exposed an invalid vanilla barrel item
model reference. Changing it to `minecraft:block/barrel` resolved the missing-model warning;
the repeated base-cable run passed 49/49 steps, including targeting, arm updates, restart and
render errors. Report: `cache/w7-ssn-base-client-fixed.json`; screenshots inspected in
`cache/client-runs/b0eebaccec318de72364c20c3d23d5e2/run-000001a24522b343-5a2f8d879bf74373ade32065e102891d/client/screenshots`.
Package SHA-256 `B6A0774E90173AACA13A65373C673567F86942B93272C1770F3412249E041B72`;
the engine is still the older diagnostic binary above. The current requester uses the native cursor and inventory transaction. Earlier world-drop
fixtures describe the prototype and are superseded by the requester delivery and recovery scenarios. To reproduce the unit and runtime checks:

```powershell
cargo test -p storagenetwork
scripts\pack-mod.ps1 -Crate storagenetwork
scripts\scenario.ps1 -Scenario tests\scenarios\storagenetwork-request-restart.txt -RunDir run\storagenetwork-request -Fresh
```

For every source change, use `cargo fmt --check`, targeted crate tests, and relevant scenarios
before treating functionality as validated. The crate is distributed as a normal `.mmc` and has
no compile-time dependency on the engine's Pumpkin types.
