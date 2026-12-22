summon minecraft:villager ~ ~ ~ {NoAI:1b,NoGravity:1b,Tags:["toxin_crowd"]}
scoreboard players remove #remaining mossback_proof 1
execute if score #remaining mossback_proof matches 1.. run function mossback_proof:crowd
