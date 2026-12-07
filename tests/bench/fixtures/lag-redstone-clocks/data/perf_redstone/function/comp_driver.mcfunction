# 22-tick repeater clock (6-tick ON pulse, non-aliasing with 1s probes) feeding analog bus z=4050..4064
setblock ~0 ~0 ~0 minecraft:redstone_wire
setblock ~1 ~0 ~0 minecraft:repeater[facing=west,delay=3]
setblock ~2 ~0 ~0 minecraft:redstone_wire
setblock ~2 ~0 ~1 minecraft:repeater[facing=north,delay=3]
setblock ~2 ~0 ~2 minecraft:redstone_wire
setblock ~1 ~0 ~2 minecraft:repeater[facing=east,delay=2]
setblock ~0 ~0 ~2 minecraft:redstone_wire
setblock ~0 ~0 ~1 minecraft:repeater[facing=south,delay=3]
setblock ~0 ~1 ~0 minecraft:observer[facing=up]
setblock ~0 ~2 ~0 minecraft:stone
setblock ~2 ~0 ~3 minecraft:repeater[facing=north,delay=1]
fill ~2 ~0 ~4 ~2 ~0 ~18 minecraft:redstone_wire
