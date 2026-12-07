# Enclosed lit stone trading/living hall (x=4096..4155, z=4096..4145, y=260..265)
fill 4096 260 4096 4155 265 4145 minecraft:stone hollow
fill 4097 261 4097 4154 264 4144 minecraft:air
fill 4100 265 4100 4150 265 4140 minecraft:sea_lantern
# Four meeting bells along the central cross-aisle
setblock 4125 261 4106 minecraft:bell
setblock 4125 261 4114 minecraft:bell
setblock 4125 261 4122 minecraft:bell
setblock 4125 261 4130 minecraft:bell
# Five aisles * 20 stalls = 100 beds, 100 workstations, 100 villagers
execute positioned 4102 261 4101 run function perf_villagers:aisle
execute positioned 4102 261 4109 run function perf_villagers:aisle
execute positioned 4102 261 4117 run function perf_villagers:aisle
execute positioned 4102 261 4125 run function perf_villagers:aisle
execute positioned 4102 261 4133 run function perf_villagers:aisle
say perf-villagers-ready
