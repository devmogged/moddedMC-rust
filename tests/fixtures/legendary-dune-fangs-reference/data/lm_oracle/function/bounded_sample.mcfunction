# Unchanged UUID => the assignment has no effect (success=0); reject replacements.
execute store success score #changed lm_fangs run data modify storage lm_oracle:fangs subject_check set from entity @s UUID
execute if score #changed lm_fangs matches 1 run data modify storage lm_oracle:fangs trace.status set value "invalid_subject_replaced"
execute if score #changed lm_fangs matches 1 run return 0
execute store result score #in_frame lm_fangs if entity @e[type=minecraft:evoker_fangs,distance=..32]
execute if score #in_frame lm_fangs matches 0 run return 0
scoreboard players operation #next lm_fangs = #rows lm_fangs
scoreboard players operation #next lm_fangs += #in_frame lm_fangs
execute if score #next lm_fangs matches 4097.. run data modify storage lm_oracle:fangs trace.status set value "invalid_row_limit"
execute if score #next lm_fangs matches 4097.. run return 0
data modify storage lm_oracle:fangs frame set value {fangs:[]}
data modify storage lm_oracle:fangs frame.sentinel_position set from entity @s Pos
data modify storage lm_oracle:fangs frame.sentinel_rotation set from entity @s Rotation
execute store result storage lm_oracle:fangs frame.elapsed int 1 run scoreboard players get #elapsed lm_fangs
execute store result storage lm_oracle:fangs frame.gametime int 1 run time query gametime
execute as @e[type=minecraft:evoker_fangs,distance=..32] run function lm_oracle:observation
data modify storage lm_oracle:fangs trace.frames append from storage lm_oracle:fangs frame
scoreboard players operation #rows lm_fangs = #next lm_fangs
execute store result storage lm_oracle:fangs trace.observations int 1 run scoreboard players get #rows lm_fangs
