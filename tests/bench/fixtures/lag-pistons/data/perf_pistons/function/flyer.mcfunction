# Flat 8-block 2-way slime+honey flying machine (2-wide in Z, 1-high in Y) shuttling x=+0..+48
# West stop (obsidian at x-1,z+1 stops west slime; lamp at x-1,z+0 triggers west observer)
setblock ~-1 ~0 ~0 minecraft:redstone_lamp
setblock ~-1 ~0 ~1 minecraft:obsidian
# East stop (obsidian at x+48,z+0 stops east honey; lamp at x+48,z+1 triggers east observer)
setblock ~48 ~0 ~0 minecraft:obsidian
setblock ~48 ~0 ~1 minecraft:redstone_lamp
# West half (slime: pistons push/pull sticky blocks directly)
setblock ~0 ~0 ~0 minecraft:observer[facing=west]
setblock ~1 ~0 ~0 minecraft:sticky_piston[facing=east]
setblock ~0 ~0 ~1 minecraft:slime_block
setblock ~1 ~0 ~1 minecraft:slime_block
# East half (honey)
setblock ~2 ~0 ~0 minecraft:honey_block
setblock ~3 ~0 ~0 minecraft:honey_block
setblock ~2 ~0 ~1 minecraft:sticky_piston[facing=west]
setblock ~3 ~0 ~1 minecraft:observer[facing=east]
