# Sophisticated Storage

The behavior reference is [26.3-1.5.137.2257 for NeoForge](https://modrinth.com/mod/sophisticated-storage/version/pvCYPOBR), SHA-1 `fa65cac4fa1227c8954128fcf6a94ef5222765ca`. The release requires Sophisticated Core 1.5.44 or later. This crate implements the mechanics in Rust and uses Minecraft's standard barrel appearance.

This slice supports oak, copper, and iron barrels with 27, 45, and 54 storage slots. The shared menu saves exact stacks in the block entity. Menu clicks compare the current slot preimage and commit the container and player state together. Survival breakage releases the barrel and its contents. A comparator reads the average slot fullness. Vanilla hoppers can add or remove items and preserve their components.

Release parity still requires the other wood and tier variants, chests, shulker boxes, limited barrels, fluid tanks, upgrades, the controller and links, configured automation, packing, sorting, locking, decoration, and the original screen behavior.
