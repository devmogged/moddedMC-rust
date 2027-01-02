data modify storage lm_oracle:fangs trace.reason set value "fangs_already_present"
execute if entity @e[type=minecraft:evoker_fangs,distance=..32] run return 0
data modify storage lm_oracle:fangs trace.sentinel set from entity @s UUID
data modify storage lm_oracle:fangs trace.initial_position set from entity @s Pos
data modify storage lm_oracle:fangs subject_check set from entity @s UUID
scoreboard players set #elapsed lm_fangs 0
scoreboard players set #rows lm_fangs 0
data remove storage lm_oracle:fangs trace.reason
data modify storage lm_oracle:fangs trace.status set value "recording"
