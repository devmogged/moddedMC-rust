# Build enclosed 25x25 dark spawning tower (x=4084..4108, z=4084..4108, y=200..232)
fill 4084 200 4084 4108 232 4108 minecraft:stone hollow
# Clear lower holding/kill floor (y=201..212) and place magma kill floor under central chute
fill 4085 201 4085 4107 212 4107 minecraft:air
fill 4094 200 4094 4098 200 4098 minecraft:magma_block
# Build 4 dark spawning tiers with central 5x5 drop chute and water flushing strips
fill 4085 213 4085 4107 213 4107 minecraft:stone
fill 4094 213 4094 4098 213 4098 minecraft:air
fill 4085 214 4094 4085 214 4098 minecraft:water
fill 4107 214 4094 4107 214 4098 minecraft:water
fill 4085 217 4085 4107 217 4107 minecraft:stone
fill 4094 217 4094 4098 217 4098 minecraft:air
fill 4094 218 4085 4098 218 4085 minecraft:water
fill 4094 218 4107 4098 218 4107 minecraft:water
fill 4085 221 4085 4107 221 4107 minecraft:stone
fill 4094 221 4094 4098 221 4098 minecraft:air
fill 4085 222 4094 4085 222 4098 minecraft:water
fill 4107 222 4094 4107 222 4098 minecraft:water
fill 4085 225 4085 4107 225 4107 minecraft:stone
fill 4094 225 4094 4098 225 4098 minecraft:air
fill 4094 226 4085 4098 226 4085 minecraft:water
fill 4094 226 4107 4098 226 4107 minecraft:water
# Low divider wall around magma pit so persistent mobs stay in the surrounding ring
fill 4093 201 4093 4099 203 4099 minecraft:stone_bricks hollow
fill 4094 201 4094 4098 203 4098 minecraft:air
# Summon 200 persistent hostile mobs (50 zombies, 50 skeletons, 50 creepers, 50 spiders) around the chamber
execute positioned 4086.5 201 4086.5 run function perf_mobs:row_pair
execute positioned 4086.5 201 4090.5 run function perf_mobs:row_pair
execute positioned 4086.5 201 4101.5 run function perf_mobs:row_pair
execute positioned 4086.5 201 4105.5 run function perf_mobs:row_pair
execute positioned 4086.5 201 4094.5 run function perf_mobs:side_pair
say perf-mob-farm-ready
