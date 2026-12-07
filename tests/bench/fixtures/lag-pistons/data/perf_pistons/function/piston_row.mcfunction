# 16 sticky pistons pushing 16 stone blocks driven by a dedicated 8-tick clock
fill ~0 ~0 ~0 ~15 ~0 ~0 minecraft:sticky_piston[facing=south]
fill ~0 ~0 ~1 ~15 ~0 ~1 minecraft:stone
fill ~0 ~0 ~-1 ~15 ~0 ~-1 minecraft:repeater[facing=north,delay=1]
fill ~0 ~0 ~-2 ~15 ~0 ~-2 minecraft:redstone_wire
setblock ~8 ~0 ~-2 minecraft:repeater[facing=west,delay=1]
execute positioned ~-4 ~0 ~-2 run function perf_pistons:clock8
setblock ~-1 ~0 ~-2 minecraft:repeater[facing=west,delay=1]
