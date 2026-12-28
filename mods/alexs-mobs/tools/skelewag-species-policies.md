# Skelewag carrier policies

The [1.22.9 Skelewag](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L45-L69) extends Monster and sets base kill experience to 10. It does not inherit the Zombie sunlight policy. [Its fluid policy](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L186-L194) disables passive currents. Only this registered species opts into the three existing native policies; a vanilla Drowned stays vanilla. Sunlight resistance does not mean fire immunity, and the XP setting is a base reward, not ten orbs per death.

Compare two ordinary packages on one matching host, in fresh isolated worlds:

- `alexs-mobs-skelewag-kill-experience`: a real Survival player kills an unequipped Drowned and Skelewag, then two Skelewags with precisely specified drop chances. Check levels and points after the orbs are gone. Guaranteed drops add no XP, a normal equipment slot may add 1–3, and an uncredited fall yields none.
- `alexs-mobs-skelewag-daylight`: expose an unequipped Drowned and Skelewag at noon alongside a shaded Skelewag. Repeat after restart; ordinary fire must still damage the exposed fish.
- `alexs-mobs-skelewag-flow-immunity`: while a passive control drifts in a flowing channel, compare a real registered Skelewag in equivalent current with another in still water and a named, nonregistered Drowned in a third flowing channel. This does not test commanded motion, pursuit or every aquatic mob.
