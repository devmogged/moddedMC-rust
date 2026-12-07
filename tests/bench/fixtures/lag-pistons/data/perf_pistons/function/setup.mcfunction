# Flat stone platform at y=260
fill 4094 260 4096 4159 260 4159 minecraft:stone
fill 4094 261 4096 4159 268 4159 minecraft:air
# 1. Four shuttling two-way slime+honey flying machines at y=265 (z=4102, 4108, 4114, 4120)
execute positioned 4100 265 4102 run function perf_pistons:flyer
execute positioned 4100 265 4108 run function perf_pistons:flyer
execute positioned 4100 265 4114 run function perf_pistons:flyer
execute positioned 4100 265 4120 run function perf_pistons:flyer
# West bumper clock (y=264 shelf, feeds lamps at x=4099, z=4102/4108/4114/4120)
fill 4094 264 4099 4099 264 4123 minecraft:stone
execute positioned 4095 265 4099 run function perf_pistons:clock8
fill 4097 265 4102 4097 265 4120 minecraft:redstone_wire
setblock 4097 265 4111 minecraft:repeater[facing=north,delay=1]
setblock 4098 265 4102 minecraft:repeater[facing=west,delay=1]
setblock 4098 265 4108 minecraft:repeater[facing=west,delay=1]
setblock 4098 265 4114 minecraft:repeater[facing=west,delay=1]
setblock 4098 265 4120 minecraft:repeater[facing=west,delay=1]
# East bumper clock (y=264 shelf, feeds lamps at x=4148, z=4103/4109/4115/4121)
fill 4148 264 4099 4154 264 4123 minecraft:stone
execute positioned 4151 265 4099 run function perf_pistons:clock8
setblock 4150 265 4101 minecraft:redstone_wire
fill 4150 265 4102 4150 265 4121 minecraft:redstone_wire
setblock 4150 265 4111 minecraft:repeater[facing=north,delay=1]
setblock 4149 265 4103 minecraft:repeater[facing=east,delay=1]
setblock 4149 265 4109 minecraft:repeater[facing=east,delay=1]
setblock 4149 265 4115 minecraft:repeater[facing=east,delay=1]
setblock 4149 265 4121 minecraft:repeater[facing=east,delay=1]
# 2. 64-piston cycling wall (4 rows * 16 sticky pistons pushing stone blocks)
execute positioned 4100 261 4132 run function perf_pistons:piston_row
execute positioned 4100 261 4138 run function perf_pistons:piston_row
execute positioned 4100 261 4144 run function perf_pistons:piston_row
execute positioned 4100 261 4150 run function perf_pistons:piston_row
# 3. 12-piston cycling 2x2 Jeb piston door
execute positioned 4126 261 4134 run function perf_pistons:piston_door
say perf-pistons-ready
