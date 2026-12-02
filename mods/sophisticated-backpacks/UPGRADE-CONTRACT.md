# Upgrade dependency contract

Status: proposed integration contract, not a published ABI or an implemented
upgrade. Release reference is the pinned Backpack source in README. The
local SophisticatedCore 26.3-1.5.44 checkout is within its declared dependency
range. Use its wrappers, settings and tests instead of inferring behavior
from their names. In particular, do
not make every installed pickup upgrade an unconditional collector.

## Reuse the interfaces that already exist

* `api/src/stacks.rs`: `ItemStacks::info` reports the actual count and native
  maximum (including components); `entity_stack` and `set_entity_stack` read
  and replace live dropped items, but do not compare or transact.
* `api/src/entities.rs`: `Entities::players`, `with_entity`,
  `Entity::player_inventory_stack` and `player_selected_slot` supply discovery
  and selected hotbar slot. Slot reads are individual snapshots, not a guard.
* `api/src/inventory_menu.rs`: `Cursor::accept/get/replace` already support
  cursor-aware control slots in our own managed view. A ghost filter can copy
  the cursor's resource without consuming it. These operations do not read
  the cursor of arbitrary player screens, or guard it in an external transfer.
* `api/src/player_transactions.rs`: `Transactions::compare` supports physical
  slots 0–35/40 and an optional custom block entity, not saved data or a
  dropped item. It explicitly lacks cross-file crash durability.
* `api/src/saved_data.rs`: `SavedData::commit` persists the opaque value by
  itself. Neither the separate player comparison nor the dropped stack
  replacement can be made atomic by calling it first or last.

## Generic contracts for the integration owner

### Pickup interception

Provide a synchronous owner-scoped callback on eligible player/item contact
before the native inventory-capacity early return, after native eligibility
checks (including pickup delay and any ownership restrictions). Supply the
borrowed player/item handles and complete item stack. Invoke only for the
same live world/entity incarnation. A pass or failed transfer must leave
ordinary pickup unchanged. After a successful mod transfer, skip vanilla
pickup for this contact even for a partial transfer, matching
`CommonEventHandler.java:310–338`; native processing may pick up the remainder
on the next contact. Count and report only committed items, and do not emit
pickup feedback twice. Never run a callback under a lock it must reacquire.

Engine touchpoint: inspected Pumpkin checkout `2115ffbe9`,
`crates/pumpkin-core/src/entity/item.rs:828–879` (player contact, delay,
capacity check, plugin event, native insert and source mutation).
The parent gitlink expects `b2c9ad9c`, which is not present in this checkout's
object store; integration must recheck that implementation before editing.
Host touchpoints: `engine/moddedmc-host/src/interaction.rs` for registration
and dispatch patterns; `stacks.rs:58–95` for item stack access and
resynchronization. Mod touchpoints: `Backpacks::register` for opt-in callback,
`Store::accessible` / `unique_carrier` for carrier validation, then the
transaction below. Use the release's inventory-provider order and
only-worn policy, and process nested upgrades only when Inception permits.

### Saved-data plus item/player transaction

Provide one generic compare-and-commit operation with an owner-scoped saved
key, expected value (distinguish absent from error), replacement bytes, and
participants chosen from physical player slots and one live dropped-item
stack. Support unchanged slot preimages as ownership guards, including chest
slot 38; validate selected hotbar and current cursor preimages when required
by the caller. Include the relevant player inventory snapshot/slot preimages
for ANY-target count accounting, even slots not changed by the transfer.
Empty slots must be distinguished from unavailable snapshots.

All preimages, world/player and item UUID/incarnation, permissions, stack
validity, duplicate slots, native limits, saved-key ownership and size must
validate before any publication. Contention, disk errors, stale cursor or
carrier, or a removed/replaced entity leave all participants unchanged.
The caller owns item-conservation logic inside its opaque saved bytes.
The operation must hold or otherwise fence the validated participants across
commit, and synchronize client-visible inventory/entity state only after
success. Expose the result without replaying a completed transaction.

The durability requirement is all-old or all-new after a forced process
crash, not merely after a graceful restart. Use a recoverable transaction
decision covering the player, dropped entity and saved-data persistence
participants, or an equivalent host guarantee; recovery must precede world
interaction and resolve a stable transaction identity idempotently. A single
saved-data write plus a live CAS is insufficient, even when both succeed.

Host touchpoints: `engine/moddedmc-host/src/player_transactions.rs`
(`parse_edits`, `prepare`, `Prepared::commit`, `compare`);
`saved_data.rs` (`write_value`, `replace_committed`, existing transaction
owner check); `stacks.rs` (item source); `inventory_menu.rs:507–563`
(managed cursor only); `inventory_menu/managed/screen.rs` (menu preimage
and change commit). The owner should use a named, versioned interface or
append-only extension, without modifying the established v1 semantics.

Mod touchpoints: `tick` for refill every five ticks, using a fresh
player/slot snapshot; `key_action` for fresh chest carrier initialization;
`Store::valid_change`, `read` and `write` for the saved store and its
invariants. An automatic transfer must not leave a managed storage page
holding stale contents: reject/retry while a conflicting root/child menu is
open or atomically refresh/revalidate its snapshot. Existing `changed`
replaces a full page, so merely checking that the same root identity is
carried is insufficient. Use stable ownership evidence, not a transient
entity ID stored across restart. Separate-player copies of the same
carrier ID remain a known ownership gap.

### Placed carrier transition

The 26.3 release stores the entire original backpack stack in its block
entity. Sneak-use first tries inventory interaction, otherwise places the
backpack facing opposite the player with source-water waterlogging.
Sneak-use with an empty hand picks it up (subject to the installed infinity
upgrade's permissions); ordinary use opens its contents. External item
access uses the wrapper's input/output inventory unless the adjacent block
is disallowed by configuration.

The saved store validates the placed-carrier ledger against the exact
storage identity, tier and dimension/position; placed identities cannot
also enter carried/nested views. The placed-transfer adapter prepares a
single archive/player/cell journal decision, including the exact carrier
component bytes, state/facing/waterlogging, all physical slots, cursor and
selection. It rejects active canonical storage views, stale entities and
occupied destinations. Physical placement and empty-hand pickup are registered
through the journal, ordinary break queues durable item output, and placed
storage pages use the same inventory identity. Installed upgrades and their
saved state are retained. Creative placement is rejected until it can clone
independent storage identities safely. Linked placed menus, upgrade controls,
rotation, automation and runtime crash checks remain open. General replaceable
blocks and obstruction checks within the atomic cell transfer need host support.

### Filter controls and matching

Player upgrade selection has a read-only native `moddedmc:item_inspection`
interface and release-backed policy in `src/player_upgrades.rs`: feeding
thresholds and cooldowns, alchemy condition defaults and potion matching,
and tool ranking. This does not activate any upgrade. The eventual caller
must use an exact source-slot and upgrade preimage, provide the native
filter and destroy-progress results, validate the holder, and commit the
effect/debit/remainder or held-tool swap as a conserved operation. Native
consumable application, active-effect/state predicates, pre-action hooks,
mob capture, upgrade settings controls and runtime acceptance remain open.

Use the cached SophisticatedCore release source, particularly
the filter attributes, matching and pickup response wrappers, plus
configuration defaults and their enabled/disabled behavior. Backpack
`ModItems.java:172–179` delegates pickup/filter behavior to that core.
`Config.java:172–179` defines basic/advanced pickup and filter slots as
9/16 and refill as 6/12; refill's advanced variant supports target selection
and block pick (`ModItems.java:208–211`).

Use persistent settings attached to the exact upgrade stack rather than
global bag settings, preserving them when extracted or transferred. A
read-only selector plus existing cursor-aware controls can implement ghost
templates without item transfer. Revalidate active context, physical root,
upgrade slot and exact upgrade preimage before saving. Manual insertion
filtering belongs in `accepts_item` / `Store::valid_change`; automatic
pickup filtering must share the source-backed matcher. Add a generic host
query for any native semantic matching or tag/component properties only
if the pinned core rules require one not already exposed. Do not guess
filter mode defaults, inversion, precedence or advanced matching.

Refill specifics independently visible in
`RefillUpgradeWrapper.java:64–98,105–149,219–241,488–523`:
configured ghost resources only; advanced targets ANY, main hand, offhand
and hotbar 1–9; clearing a filter clears its target; new target defaults to
ANY. Every five ticks, subtract matching cursor quantity from the missing
count, simulate exact source extraction, fill only accepted destinations
and debit exactly the accepted amount. ANY tops up matching stacks before
trying empty slots; a specific occupied nonmatching slot accepts zero.
Use native item maximum via existing `ItemStacks::info`, not a blanket 64.
Block pick (`156–193`) additionally needs a pre-native pick hook and guarded
selected-slot change; no guessed block-pick implementation here.

## Deterministic acceptance fixtures (to implement with the generic host)

Each row is an independent fixture with an initialized one-count carrier,
an enabled/configured upgrade, no other relevant stacks unless specified,
and a fresh saved-data record. Counts are exact; compare all untouched
slots and components as well. Inject races with barriers after snapshot,
before prepare; do not rely on random tick timing. For pickup, use a
survival player and an eligible item entity with delay zero.

| Case | Initial state / trigger | Required result |
| --- | --- | --- |
| Pickup with full player inventory | all 36 slots occupied (one is the carrier); empty bag; matching diamond entity x7 | bag diamond x7, item gone, player unchanged, one pickup report x7 |
| Pickup partial | bag has only diamond x60 and all other slots blocked; entity diamond x7 | bag x64, entity x3; native pickup suppressed on this contact |
| Pickup full / no match | no accepting bag slot or filter rejects item; full player inventory; entity x7 | no mutation, no mod pickup report, ordinary pickup allowed |
| Pickup race | snapshot entity x7; competing mutation changes it to x3 before prepare | reject; bag unchanged; entity remains x3 |
| Refill partial | bag diamond x10; selected hotbar diamond x60; matching cursor x2 | bag x8; hotbar x62; cursor x2 |
| Refill blocked target | bag diamond x10; target contains stone x1 | unchanged |
| Refill ANY full | bag diamond x10; player inventory full with no diamonds or free slots | unchanged |
| Refill race | bag diamond x10; snapshot hotbar diamond x60; change to x61 before prepare | reject; bag x10 and hotbar x61 |
| Native limits | bag ender pearl x10; target pearl x15, empty cursor | bag x9; target x16 |
| Carrier ownership race | move the carrier or replace with another identity after snapshot | transaction rejected even if destination/source match |
| Nested ownership | child in exact parent slot, then remove parent Inception or move child before prepare | child and player unchanged; no transfer |
| Stale managed page | open bag page before an upgrade changes that page | either defer transfer or refresh view; a later manual click cannot overwrite the newer value |
| Foreign key | transaction dispatched for another module's saved key | reject before all mutations |
| Ghost filter | copy held diamond template to advanced refill slot; choose offhand; close/reopen, extract upgrade, reinstall and restart | cursor quantity unchanged by configuration; template and target preserved on upgrade; clearing template resets target |
| Crash before durable decision | run pickup x7 and refill x4 separately; terminate after prepare before commit decision | restart all-old, no duplicate or missing items |
| Crash after durable decision | terminate at every boundary between saved/player/entity publication; restart twice | all-new after each restart, exact original total, no replay or second pickup |

Filter allow/deny, component/tag matching, basic/advanced UI behavior and
multi-upgrade precedence need additional exact expected fixtures traced
through the cached core source. These are acceptance specifications;
they have not been run and do not claim gameplay parity.
