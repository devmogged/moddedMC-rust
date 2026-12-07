# 12-tick repeater loop clock (4-tick ON pulse, non-aliasing with 1s probes)
setblock ~0 ~0 ~0 minecraft:redstone_wire
setblock ~1 ~0 ~0 minecraft:repeater[facing=west,delay=1]
setblock ~2 ~0 ~0 minecraft:redstone_wire
setblock ~2 ~0 ~1 minecraft:repeater[facing=north,delay=2]
setblock ~2 ~0 ~2 minecraft:redstone_wire
setblock ~1 ~0 ~2 minecraft:repeater[facing=east,delay=1]
setblock ~0 ~0 ~2 minecraft:redstone_wire
setblock ~0 ~0 ~1 minecraft:repeater[facing=south,delay=2]
setblock ~0 ~1 ~0 minecraft:observer[facing=up]
setblock ~0 ~2 ~0 minecraft:stone
