# Flat stone platform at y=260
fill 4094 260 4044 4159 260 4159 minecraft:stone
fill 4094 261 4044 4159 264 4159 minecraft:air
# 1. 256 observer clocks (16 rows * 16 pairs)
execute positioned 4098 261 4098 run function perf_redstone:obs_row
execute positioned 4098 261 4100 run function perf_redstone:obs_row
execute positioned 4098 261 4102 run function perf_redstone:obs_row
execute positioned 4098 261 4104 run function perf_redstone:obs_row
execute positioned 4098 261 4106 run function perf_redstone:obs_row
execute positioned 4098 261 4108 run function perf_redstone:obs_row
execute positioned 4098 261 4110 run function perf_redstone:obs_row
execute positioned 4098 261 4112 run function perf_redstone:obs_row
execute positioned 4098 261 4114 run function perf_redstone:obs_row
execute positioned 4098 261 4116 run function perf_redstone:obs_row
execute positioned 4098 261 4118 run function perf_redstone:obs_row
execute positioned 4098 261 4120 run function perf_redstone:obs_row
execute positioned 4098 261 4122 run function perf_redstone:obs_row
execute positioned 4098 261 4124 run function perf_redstone:obs_row
execute positioned 4098 261 4126 run function perf_redstone:obs_row
execute positioned 4098 261 4128 run function perf_redstone:obs_row
# 2. 64 repeater loop clocks (4 rows * 16 loops)
execute positioned 4098 261 4132 run function perf_redstone:rep_row
execute positioned 4098 261 4136 run function perf_redstone:rep_row
execute positioned 4098 261 4140 run function perf_redstone:rep_row
execute positioned 4098 261 4144 run function perf_redstone:rep_row
# 3. 8 long redstone dust lines updating every tick (4 even + 4 odd phase)
execute positioned 4096 261 4070 run function perf_redstone:dust_even
execute positioned 4096 261 4072 run function perf_redstone:dust_odd
execute positioned 4096 261 4074 run function perf_redstone:dust_even
execute positioned 4096 261 4076 run function perf_redstone:dust_odd
execute positioned 4096 261 4078 run function perf_redstone:dust_even
execute positioned 4096 261 4080 run function perf_redstone:dust_odd
execute positioned 4096 261 4082 run function perf_redstone:dust_even
execute positioned 4096 261 4084 run function perf_redstone:dust_odd
# 4. 8 comparator chains (24 comparators each = 192 comparators) driven by an 8-tick analog bus
execute positioned 4095 261 4046 run function perf_redstone:comp_driver
execute positioned 4098 261 4050 run function perf_redstone:comp_chain
execute positioned 4098 261 4052 run function perf_redstone:comp_chain
execute positioned 4098 261 4054 run function perf_redstone:comp_chain
execute positioned 4098 261 4056 run function perf_redstone:comp_chain
execute positioned 4098 261 4058 run function perf_redstone:comp_chain
execute positioned 4098 261 4060 run function perf_redstone:comp_chain
execute positioned 4098 261 4062 run function perf_redstone:comp_chain
execute positioned 4098 261 4064 run function perf_redstone:comp_chain
say perf-redstone-ready
