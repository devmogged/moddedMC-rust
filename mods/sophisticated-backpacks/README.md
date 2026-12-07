# Sophisticated Backpacks (partial independent implementation)

Behavior reference: 26.3-3.26.23.2266, upstream commit
`98c17fc2e94339fb735842c410a3ea36f8e03b48`. The carried-over storage code
was originally checked against 1.21.11-3.26.4.2261. The six default tier
capacities and upgrade registry were rechecked against 26.3. Core recipe
semantics were checked against SophisticatedCore 26.3-1.5.44
(`576e6c4e30a4abdd849173bbb3fe6829b3f47781`), within the release's declared
dependency range. Upstream code and assets are
all rights reserved; this crate contains independently written Rust and
uses vanilla item models.
The companion's chest armor layer additionally renders independent backpack
geometry using vanilla textures. Its body and trim use the backpack's saved
dye colors (including legacy keys), and the buckle distinguishes the six tiers.
Original upstream geometry and textures are not distributed.

Right-click a backpack in hand to initialize and open it. The companion
B action checks the chest, offhand and then main inventory. On hosts with
player slot transactions it also initializes a new backpack in the offhand
or main inventory using a compare-and-replace of the exact stack. A new
equipped backpack must still be opened in hand first. The chest
equipment slot accepts backpacks. Stock inventory screens expose 45
storage slots per page, with previous/next arrows and a smithing table
button for the upgrade slots. The tier capacities are 27/45/54/81/108/120
storage slots and 1/1/2/3/5/7 upgrade slots respectively.
At startup, `config/sophisticated-backpacks/tiers.json` may override
each tier independently, for example
`{"leatherBackpack":{"inventorySlotCount":36,"upgradeSlotCount":2},"netheriteBackpack":{"inventorySlotCount":144,"upgradeSlotCount":10}}`.
The supported ranges are 1–144 inventory slots and 0–10 upgrade slots.
Saved slot profiles survive restart; existing backpacks expand on open
or placement and retain their saved capacity if the configured counts
decrease, including on a tier transition.

Inventory edits commit through the managed menu transaction. Contents
are stored by backpack identity in world saved data.
Each deferred open and menu binds the player's entity ID and UUID;
commits also check the acting player's UUID. This uses the existing mobs
taming interface for UUID lookup. It does not establish exclusive ownership
of duplicate physical carriers across players.
With Inception installed, one level of backpacks can be stored; children cannot
themselves have Inception, and the upgrade cannot be removed until the children
have been taken out.
The bundle button on a parent storage page opens a read-only child selector.
Click a child to open its storage and upgrade pages; the arrow in slot 47
returns to the parent page. Child identity initialization and the parent slot
update are saved together. All child writes revalidate that exact parent slot
and the parent's Inception upgrade. A carrier must contain exactly one backpack;
malformed stacked carriers cannot open storage or be inserted as children.
Hand use, key opening, nested selection and shaped tier crafting distinguish
absent identity metadata from malformed metadata. Only absence permits a
new identity; zero, empty, wrong-type or wrong-length identities are rejected
without overwriting them. Key opening skips malformed carriers.
Hand use reads the full stack through the existing interaction BlockUse
extension. An explicitly removed custom-data component can be initialized
without leaving a conflicting removal marker.
Legacy invalid nested carriers can be extracted individually even when other
invalid carriers remain; new insertions must still pass every nesting check.
Previously corrupted bags containing descendants cannot be newly nested.
Legacy self-references and mutual reference cycles remain locked: opening
them to extract the conflicting carrier could release a duplicate identity.
Recovery needs a trusted ownership audit and an atomic repair that preserves
the stored contents; no automatic deletion or reassignment is performed.
Hand and B-key root opens report a lockout above the hotbar when the carrier
is missing, changed or duplicated in the player's inventory, the saved record
is missing/unavailable or invalid, the carrier tier is too low, or the storage
identity is referenced by a stored carrier (including cycles). Feedback is
sent only to the verified requesting player after releasing the store lock.
The first valid key carrier keeps priority even when its storage is locked.
Malformed hand carriers report a reason without assigning an identity; the
B key still skips them. New hand or main/offhand key carriers report failed
identity reservation, persistence or carrier updates. A failed update may
leave an empty reserved record; its identity is never reused.
Deferred nested navigation also reports lockouts to its verified owner.
The selector compares the chosen slot against the exact stack shown when
the menu opened; changed or missing carriers require reopening the selector.
Malformed carriers, inaccessible parent or child records, duplicate
references, lost Inception access and failed initialization or tier-growth
persistence do not open a new view. No replacement identity is assigned
to an existing malformed or dangling carrier.
For real-client acceptance, try each locked carrier by hand and by B: expect
the reason above the hotbar, no editable menu, and unchanged carrier and saved
contents. A valid higher-tier carrier must still open and grow its storage.
This adapts the release's slot-selected
navigation (BackpackOpenPayload.java:60–70) to stock inventory screens.
Storage allows vanilla shulker boxes by default, matching the current release.
Startup `config/sophisticated-backpacks/storage.json` accepts
`{"containerItemsDisallowed":true,"disallowedItems":["minecraft:diamond"],"maxUpgradesPerStorage":["stack_upgrades|3","furnace_upgrades|1","jukebox_upgrades|1","magnet_upgrade|2"]}`.
The container restriction recognizes vanilla shulker boxes and native items
declared in the live `moddedmc:non_nestable_container_items` item tag. Native
ports can publish that tag for item types that cannot fit inside containers;
backpacks remain exempt from this rule and use the separate Inception guards.
Explicit item IDs also apply to
automatic insertion and storage-bound processing results, without preventing
legacy items from being extracted by deposit, refill or block pick.
Upgrade slots enforce the configured item/group counts
and fixed upgrade-family conflicts. Previously stored items and excess upgrades
can be removed without being trapped.
Startup `nerfs.json` in the same directory supports
`{"tooManyBackpacksSlowness":true,"maxNumberOfBackpacks":3,"slownessLevelsPerAdditionalBackpack":1.0,"nerfEffect":"minecraft:slowness","onlyWornBackpackTriggersUpgrades":true}`.
The optional encumbrance effect refreshes every 40 ticks for 80 ticks,
rounds up additional-backpack levels, and caps at level ten. Worn-only
admission applies to carried automatic upgrade ticks, pickup/magnets,
refill, and tank/battery processing; manual actions and placed backpacks
are unaffected. Manual jukebox controls remain available; with the option
enabled, only equipment slots (including the selected main hand and offhand)
refresh carried playback. A temporary move into ordinary inventory can
resume playback before the keep-alive timeout.
Carried magnet XP collection requires the guarded ground custody extension
from host PR #2024 (a7e894e6d). The orb debit, tank archive credit and exact
player checkpoint are journaled together; a changed inventory, cursor,
selection or live menu invalidates the captured token. Placed magnets
continue to use the existing ground experience journal.
Unknown legacy upgrade-slot items are also extractable. Only a single-item
Inception stack grants nesting access; malformed stacked upgrades cannot be
installed.
Tier crafting retains the input components and identity; capacity expands
when the upgraded carrier is next opened. The shaped tier finisher rejects
non-singleton inputs and results to avoid copying a shared identity. Netherite
uses the native smithing transform; malformed input rejection there depends on
the host. Recipes use vanilla equivalents of loader tags. All 76 non-dye
release recipes have vanilla-shaped or native smithing equivalents.
The 19 next-tier recipes with a real input upgrade preserve its component
patch (Core UpgradeNextTierRecipe.java); next-tier recipes that consume
only an upgrade base use ordinary shaped crafting. Conversion items are
registered separately from installable upgrades; applying them still
requires the stack-limit mechanic. Netherite backpacks have the native
fire-resistance component in their item defaults (ModItems.java:165–167).
The five shaped tier recipes and 19 upgrade finishers use the mod ID namespace
`sophisticated-backpacks:` required by the crafting finisher interface; item
IDs retain the original `sophisticatedbackpacks:` namespace.
External datapacks or commands that refer to these upstream recipe IDs must
use the new recipe namespace; existing backpack stacks and stored contents
are unaffected.

Portable processing: install a compacting, advanced compacting, crafting,
stonecutter, smithing or anvil upgrade and open the crafting-table control on the
first storage page. The processing page operates on the same saved slots:
compacting uses the item in slot 1 (reversible native 2x2 recipes, also 3x3
for the advanced upgrade); crafting uses slots 1–9 as a 3x3 grid;
stonecutting uses slot 1 if there is exactly one native result. Each click performs one
operation and saves debits, outputs and crafting remainders together only
if everything fits. Stale menus, missing upgrades, opaque carrier data and
unsupported recipes fail without changing inventory. This is a manual
stock-screen adaptation, not automatic insert-time compaction or the
release's dedicated tool menus. Cooking requires native typed recipe,
time and XP queries.

The smithing upgrade opens its own managed page from the upgrade slot or
processing control, including the upgrade slot of a nested backpack. The first three slots hold the template, base and
addition on the upgrade item itself; the fifth slot previews the native
smithing result. Click the result to consume one of each input and deposit
the output into backpack storage. If the output does not fit, the inputs
are unchanged. Input changes are checked against the live recipe manager's
template, base and addition predicates. Existing inputs can be removed even
after recipes change. Result controls do not yet support shift-click or
transactional result pickup into the cursor/player inventory.

The anvil upgrade has a separate managed page, also accessible from its
upgrade slot. Put the base item and optional addition in the first two slots;
the third slot previews the native result and the screen shows its level cost.
Click the result to pay the native cost and store the output in the backpack,
provided it fits. Inputs and rename state stay on the upgrade item when removed.
For renaming, close the menu, hold the backpack and use
`/backpackanvil name <upgrade-slot> "new name"` (slots are numbered from 1).
`/backpackanvil clear <upgrade-slot>` removes a custom name;
`/backpackanvil name <upgrade-slot>` preserves the current item name.
Reopen the upgrade to view the result. The generic managed menu has no native
text field or direct output-to-cursor transaction; the command and storage
output are the current adaptation.

Inception's upgrade page has an inventory-order control (chest = main first,
bundle = nested first). The selection travels with the upgrade. The optional
`inception.json` in the mod data directory accepts
`upgradesUseInventoriesOfBackpacksInBackpack` and
`upgradesInContainedBackpacksAreFunctional` (both default to true).
Pickup, refill, feeding and alchemy on the parent can use nested inventories;
nested feeding, alchemy, pumps, tanks, batteries and processing tick with the
root carrier while its menu is closed. Placed backpacks expose their battery FE
on all six faces through the optional Create stationary energy service, including
Inception's configured order. External item FE for carried backpacks still needs
a world-aware transactional provider; the pure item API cannot edit the archive.
Cross-owner energy transfers are not crash-atomic, and the battery menu's display
may need reopening after an external transfer.

Other upgrade effects
(pickup/filter/magnet, feeding,
automatic compacting/void, refill/restock/deposit, cooking, tank/pump,
XP, battery, mob catcher, jukebox, everlasting, alchemy and infinity) are
unimplemented. Crafting an upgrade does not imply its effect is available.
Stack upgrades use exact logical storage counts on the wide-menu host extension;
native player/cursor counts remain unchanged. Default stack multipliers,
cross-page downgrade guards and all ten right-click tier conversions are
implemented, pending coordinator runtime validation. Dye crafting preserves carrier identity
and independent body/trim colors; native model tinting remains. Settings, full linked storage,
deduplication across players, release-accurate worn rendering and its displayed
inventory item, the dedicated companion screen, placed backpacks, entity backpack
spawns and loot are also missing. No blocks are added.
The saved-data map is serialized as a whole, so large inventories may
reach the host saved-data size limit; abandoned identities are retained.
New identities are reserved in the saved-data map before they are published
on a stack, using synchronous persistence when supported by the host. A
failed slot comparison may leave an empty reservation; its ID is never reused.
The allocation watermark includes identifiable legacy carriers in storage and
upgrade slots, including references to missing records. Extracting such a
carrier persists that watermark so it cannot later acquire unrelated contents.

### Linked storage (partial)

Craft an Ender Linker using the source recipe (five obsidian, two blaze rods,
two ender pearls). For now, split off one linker, put it in the first slot of
an opened, initialized backpack and click the Ender Linker control at slot 51
(zero-based). A blank linker creates a group or binds to the existing group.
Move that bound linker to slot 0 of a different, otherwise empty backpack
with no installed upgrades; the same control consumes it and creates a
secondary endpoint. Both backpacks then open the primary's inventory and
upgrade capacities. Group ownership records the creator; access requires a
live, unique endpoint carrier, not ownership of the original group.

The grindstone control (50) clears a bound linker in slot 0; the shears (52)
detach a secondary without copying any shared contents. The primary cannot
be detached by that action. Group metadata, consumed/bound linker and
canonical contents reside in the same saved-data record; no external stack
is rewritten by these management controls. Concurrent page changes compare
the exact host preimage and reject stale group membership; reopen to refresh.
Lost-carrier proof, placed endpoints, release right-click/crafting interactions,
secondary tier-upgrade admission and Inception inside linked storage still
require the appropriate lifecycle/transaction integrations. The ordinary
managed inventory transfers still inherit the existing host durability
limitations; the durable journal must cover cross-file player/block changes.

Release parity checklist (unit-checked; live scenarios remain pending):
- [x] Tier capacities, identity-preserving tier recipes and storage pages.
- [x] One-level Inception storage and upgrade installation constraints.
- [x] First-open key initialization for main/offhand; armor CAS is pending.
- [x] Nested storage selection, return navigation, and child identity
  initialization; Inception cannot be installed in a child
  (InceptionUpgradeItem.java:33–42).
- [ ] Nested upgrade execution.
- [ ] Pickup: pre-pickup interception and a transaction including the item
  entity and saved storage (CommonEventHandler.java:310–338).
- [ ] Filter: SophisticatedCore filter semantics and persistent filter
  controls (ModItems.java:173–180); matching-range core source is cached,
  but the port has not implemented the controls or matcher.
- [ ] Refill: persistent filter slots, target selection and atomic transfer
  between player slots and saved storage (RefillUpgradeWrapper.java:105–149).
- [ ] Runtime verification of the new key-initialization and nested-view scenarios.
- [x] Non-dye recipes and component-preserving upgrade transitions.
- [x] Native dye crafting and independent saved body/trim colors.
- [ ] Independent body/trim model colors on the client.
- [ ] Conversion application and stack limit changes; see the upgrade contract.
- [ ] Runtime verification of upgrade crafting and netherite fire resistance.

The [upgrade dependency contract](UPGRADE-CONTRACT.md) specifies the remaining
generic operations, existing SDK support and deterministic acceptance cases.
The [release parity ledger](PARITY.md) maps every upgrade family and remaining
feature to its queue task and acceptance case.

Scenarios: `tests/scenarios/sophisticated-backpacks*.txt`.
