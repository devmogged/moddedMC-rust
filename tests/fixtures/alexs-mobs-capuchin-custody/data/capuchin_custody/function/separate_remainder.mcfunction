# Move the egg only AFTER the AI naturally reduces its count from three to two.
# Leave its stack, components, identity, and the animal's health untouched.
execute as @e[type=minecraft:item,tag=capuchin_stack,x=1034,y=185,z=1034,distance=..3,nbt={Item:{id:"minecraft:egg",count:2}}] run tp @s 1054.5 185 1034.5
