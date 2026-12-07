# Classic 12-sticky-piston 2x2 Jeb flush door cycling open/closed on a 16-tick clock
# Left extender pistons (x+0, z+0..z+1, y+0..y+1) facing east
fill ~0 ~0 ~0 ~0 ~1 ~1 minecraft:sticky_piston[facing=east]
# Left door-push pistons (x+1, z+1, y+0..y+1) facing south
fill ~1 ~0 ~1 ~1 ~1 ~1 minecraft:sticky_piston[facing=south]
# Right extender pistons (x+5, z+0..z+1, y+0..y+1) facing west
fill ~5 ~0 ~0 ~5 ~1 ~1 minecraft:sticky_piston[facing=west]
# Right door-push pistons (x+4, z+1, y+0..y+1) facing south
fill ~4 ~0 ~1 ~4 ~1 ~1 minecraft:sticky_piston[facing=south]
# 2x2 stone door blocks
fill ~1 ~0 ~2 ~1 ~1 ~2 minecraft:stone
fill ~4 ~0 ~2 ~4 ~1 ~2 minecraft:stone
# Top redstone wiring (y+2): immediate extender power + delayed 2-tick door-push power
fill ~0 ~2 ~0 ~5 ~2 ~1 minecraft:stone
setblock ~0 ~3 ~0 minecraft:redstone_wire
setblock ~0 ~3 ~1 minecraft:redstone_wire
setblock ~1 ~3 ~0 minecraft:redstone_wire
setblock ~2 ~3 ~0 minecraft:redstone_wire
setblock ~3 ~3 ~0 minecraft:redstone_wire
setblock ~4 ~3 ~0 minecraft:redstone_wire
setblock ~5 ~3 ~0 minecraft:redstone_wire
setblock ~5 ~3 ~1 minecraft:redstone_wire
setblock ~1 ~3 ~1 minecraft:repeater[facing=north,delay=2]
setblock ~4 ~3 ~1 minecraft:repeater[facing=north,delay=2]
# 16-tick drive clock feeding top wiring at (x+2, y+3, z-1)
fill ~1 ~2 ~-3 ~4 ~2 ~-1 minecraft:stone
setblock ~2 ~3 ~-1 minecraft:redstone_wire
setblock ~2 ~3 ~-2 minecraft:repeater[facing=west,delay=4]
setblock ~3 ~3 ~-2 minecraft:redstone_wire
setblock ~3 ~3 ~-3 minecraft:repeater[facing=south,delay=4]
setblock ~2 ~3 ~-3 minecraft:redstone_wire
setblock ~1 ~3 ~-3 minecraft:repeater[facing=east,delay=4]
setblock ~1 ~3 ~-2 minecraft:redstone_wire
setblock ~1 ~3 ~-1 minecraft:repeater[facing=north,delay=4]
setblock ~2 ~4 ~-1 minecraft:observer[facing=up]
setblock ~2 ~5 ~-1 minecraft:stone
