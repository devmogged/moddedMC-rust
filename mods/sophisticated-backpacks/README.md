# Sophisticated Backpacks (partial independent implementation)

Behavior reference: 1.21.11-3.26.4.2261, upstream 1.21.11 branch commit
`607ac96b9ebd9189ec819d306978a99cd7a03a21`. Upstream code and assets are
all rights reserved; this crate contains independently written Rust and
uses vanilla item models.

Right-click a backpack in hand to initialize and open it. The companion
B action opens an initialized backpack, checking the chest, offhand and then
main inventory. New backpacks must first be opened in hand. The chest
equipment slot accepts backpacks. Stock inventory screens expose 45
storage slots per page, with previous/next arrows and a smithing table
button for the upgrade slots. The tier capacities are 27/45/54/81/108/120
storage slots and 1/1/2/3/5/7 upgrade slots respectively.

Inventory edits commit through the managed menu transaction. Contents
are stored by backpack identity in world saved data. With Inception installed,
one level of backpacks can be stored; children cannot themselves have Inception,
and the upgrade cannot be removed until the children have been taken out.
Storage rejects vanilla shulker boxes by default. Upgrade slots accept registered
upgrades and enforce the release's default stack, cooking and jukebox group limits
and unique Inception, Everlasting, tool-swapper and mob-catcher families. Previously
stored shulker boxes and excess upgrades can be removed without being trapped.
Tier crafting retains the input components and identity; capacity expands
when the upgraded carrier is next opened. Netherite uses the native smithing
transform. Recipes use vanilla equivalents of loader tags.
The five shaped tier recipes use the mod ID namespace
`sophisticated-backpacks:` required by the crafting finisher interface; item
IDs retain the original `sophisticatedbackpacks:` namespace.
External datapacks or commands that refer to the old five recipe IDs must
use the new recipe namespace; existing backpack stacks and stored contents
are unaffected.

Limitations: Inception permits storage but does not expose nested inventories
or run their upgrades. Other upgrade effects (pickup/filter/magnet, feeding,
compacting/void, refill/restock/deposit, cooking and crafting tools, tank/pump,
XP, battery, mob catcher, jukebox, everlasting, alchemy and infinity) are
unimplemented. Stack upgrades need a host capability that raises the native
stack maximum; stack conversion items, other upgrade recipes and dyeing are
missing. Settings, linked storage, deduplication across players, worn
rendering, the dedicated companion screen, placed backpacks, entity backpack
spawns and loot are also missing. No blocks are added.
The saved-data map is serialized as a whole, so large inventories may
reach the host saved-data size limit; abandoned identities are retained.

Scenarios: `tests/scenarios/sophisticated-backpacks*.txt`.
