scoreboard players add #ticks sd_edge_ticks 1
execute if entity @e[type=minecraft:ravager,nbt={data:{moddedmc:{mob:"saintsdragons:stegonaut"}}},x=1028,y=80,z=1028,distance=..96] run scoreboard players set #seen sd_edge_ticks 1
execute if entity @a[name=gateqa,gamemode=creative] unless entity @a[name=gateqa,x=1028.5,y=80.5,z=1028.5,distance=..0.24] run scoreboard players set #escaped sd_edge_ticks 1
execute if entity @a[name=quartqa,gamemode=creative] unless entity @a[name=quartqa,x=1032.5,y=80.5,z=1028.5,distance=..0.24] run scoreboard players set #escaped sd_edge_ticks 1
