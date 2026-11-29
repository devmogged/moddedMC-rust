# Sophisticated Backpacks (partial independent implementation)

Behavior reference: 1.21.11-3.26.4.2261, upstream 1.21.11 branch commit
`607ac96b9ebd9189ec819d306978a99cd7a03a21`. Upstream code and assets are
all rights reserved; this crate contains independently written Rust and
uses vanilla item models.

Right-click a backpack in hand to initialize and open it. The companion
B action opens an initialized equipped or carried backpack. The chest
equipment slot accepts backpacks. Stock inventory screens expose 45
storage slots per page, with previous/next arrows and a smithing table
button for the upgrade slots. The tier capacities are 27/45/54/81/108/120
storage slots and 1/1/2/3/5/7 upgrade slots respectively.

Inventory edits commit through the managed menu transaction. Contents
are stored by backpack identity in world saved data. Backpacks cannot
be nested; upgrade slots only accept registered upgrade items.

Limitations: upgrade items can be installed and removed, but their
effects are not implemented. Stack upgrades need a host capability
that raises the native stack maximum. Tier conversion crafting needs
a safe component-preserving recipe transform; no lossy conversion is
registered. Only the base backpack has a crafting recipe (using vanilla
ingredients rather than loader tags). Worn backpack rendering and the
dedicated companion screen are not implemented. No blocks are added.
The saved-data map is serialized as a whole, so large inventories may
reach the host saved-data size limit; abandoned identities are retained.

Scenario: `tests/scenarios/sophisticated-backpacks.txt`.
