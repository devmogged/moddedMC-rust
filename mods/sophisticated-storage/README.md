# Sophisticated Storage

The behavior reference is [26.3-1.5.137.2257 for NeoForge](https://modrinth.com/mod/sophisticated-storage/version/pvCYPOBR), SHA-1 `fa65cac4fa1227c8954128fcf6a94ef5222765ca`. The release requires Sophisticated Core 1.5.44 or later. This crate implements the mechanics in Rust and uses Minecraft's barrel model and a chest model built from Minecraft textures.

The six normal barrel tiers have 27, 45, 54, 81, 108, and 132 inventory slots. Gold, diamond, and netherite barrels use pages in the stock container screen. The arrow advances to the next page. The shared menu saves exact stacks in the block entity. Menu clicks compare the current slot preimage and commit the container and player state together. Survival breakage releases the barrel and its contents. The same six tiers are available as single chests. A solid block or sitting cat above a chest prevents it from opening. A comparator reads the average slot fullness. Vanilla hoppers can add or remove items and preserve their components.

The six shulker box tiers face the clicked surface when placed and need half a block of clearance in front of the lid. A mined box normally carries its exact inventory to the next placement. If that inventory exceeds the host's item stack size limit, the contents drop separately. Shulker boxes reject other shulker boxes in both the menu and automation.

Release parity still requires wood variants and special barrel states, double chests, shulker lid animation and linked item behavior, limited barrels, fluid tanks, upgrades, the controller and links, configured automation, packing, sorting, locking, decoration, and the original screen behavior.
