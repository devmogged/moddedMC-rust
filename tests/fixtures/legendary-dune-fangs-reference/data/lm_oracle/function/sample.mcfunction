execute store result score #subjects lm_fangs if entity @e[type=legendary_monsters:dune_sentinel,distance=0..]
execute unless score #subjects lm_fangs matches 1 run data modify storage lm_oracle:fangs trace.status set value "invalid_subject_count"
execute unless score #subjects lm_fangs matches 1 run return 0
execute as @e[type=legendary_monsters:dune_sentinel,distance=0..,limit=1] at @s run function lm_oracle:bounded_sample
scoreboard players add #elapsed lm_fangs 1
execute if score #elapsed lm_fangs matches 600.. if data storage lm_oracle:fangs trace{status:"recording"} run function lm_oracle:stop
