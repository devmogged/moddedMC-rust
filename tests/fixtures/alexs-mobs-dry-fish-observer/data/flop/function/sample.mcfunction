scoreboard players add seen flp 1
# Match the actor’s feet, not the bounding box or the fixed observer's position.
# Reuse the exact current X/Z; only vertical separation from the floor counts.
execute at @s positioned ~ 187 ~ unless entity @s[distance=..0.099] run scoreboard players add elevated flp 1
execute if entity @s[nbt={OnGround:1b}] run scoreboard players add contacts flp 1
