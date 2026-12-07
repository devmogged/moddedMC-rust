# 10 beds (z=0..1), 3-block walkable corridor (z=2..4), 10 distinct workstations (z=5), 10 villagers (z=3)
setblock ~0 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~0 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~0 ~0 ~5 minecraft:lectern
summon minecraft:villager ~0.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~2 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~2 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~2 ~0 ~5 minecraft:composter
summon minecraft:villager ~2.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~4 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~4 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~4 ~0 ~5 minecraft:barrel
summon minecraft:villager ~4.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~6 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~6 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~6 ~0 ~5 minecraft:smithing_table
summon minecraft:villager ~6.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~8 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~8 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~8 ~0 ~5 minecraft:cartography_table
summon minecraft:villager ~8.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~10 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~10 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~10 ~0 ~5 minecraft:fletching_table
summon minecraft:villager ~10.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~12 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~12 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~12 ~0 ~5 minecraft:loom
summon minecraft:villager ~12.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~14 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~14 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~14 ~0 ~5 minecraft:stonecutter
summon minecraft:villager ~14.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~16 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~16 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~16 ~0 ~5 minecraft:grindstone
summon minecraft:villager ~16.5 ~0 ~3.5 {Tags:["perf_villager"]}

setblock ~18 ~0 ~1 minecraft:red_bed[facing=north,part=foot]
setblock ~18 ~0 ~0 minecraft:red_bed[facing=north,part=head]
setblock ~18 ~0 ~5 minecraft:blast_furnace
summon minecraft:villager ~18.5 ~0 ~3.5 {Tags:["perf_villager"]}
