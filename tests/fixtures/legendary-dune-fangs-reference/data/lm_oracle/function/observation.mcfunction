# Reset every row: absent owner/warmup must remain absent, not inherit another's value.
data modify storage lm_oracle:fangs row set value {}
data modify storage lm_oracle:fangs row.uuid set from entity @s UUID
data modify storage lm_oracle:fangs row.pos set from entity @s Pos
data modify storage lm_oracle:fangs row.rotation set from entity @s Rotation
execute if data entity @s Warmup run data modify storage lm_oracle:fangs row.warmup set from entity @s Warmup
execute if data entity @s Owner run data modify storage lm_oracle:fangs row.owner set from entity @s Owner
data modify storage lm_oracle:fangs frame.fangs append from storage lm_oracle:fangs row
