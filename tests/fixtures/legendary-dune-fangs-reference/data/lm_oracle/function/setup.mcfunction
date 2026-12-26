scoreboard objectives add lm_fangs dummy
data modify storage lm_oracle:fangs trace set value {status:"not_started",reason:"expected_one_loaded_sentinel",frames:[],observations:0}
execute store result score #subjects lm_fangs if entity @e[type=legendary_monsters:dune_sentinel,distance=0..]
execute if score #subjects lm_fangs matches 1 as @e[type=legendary_monsters:dune_sentinel,distance=0..,limit=1] at @s run function lm_oracle:arm
