# A Skelewag is not a vanilla Drowned

The pinned [1.22.9 entity](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L45-L69) extends Monster, is undead, and sets its base experience reward to 10. It does not inherit Zombie's sunlight ignition. The native model uses a Drowned carrier; before the changes below, a player earned only 5 XP for an unequipped Skelewag, and the exposed fish had 146 fire ticks at noon.

## Survival kill credit, not a forced payout

The [XP scenario](../../../tests/scenarios/alexs-mobs-skelewag-kill-experience.txt) uses a real Survival player and sword attacks at separate locations. At each kill it checks the player's experience again after all nearby orbs have gone:

- An unequipped vanilla Drowned pays 5 points. An unequipped Skelewag pays 10 (level 1 plus 3 points).
- A Skelewag holding a guaranteed-drop arrow still pays 10. With one additional eligible equipment slot, the player received 13; the original native bonus can roll 1–3, so the scenario permits 11–13.
- A fresh Skelewag killed by a fall with no prior player damage pays no XP. The player remains at level 0, has no points, and no orb remains.

## Sunlight is not fire immunity

The [daylight scenario](../../../tests/scenarios/alexs-mobs-skelewag-daylight.txt) compares an exposed vanilla Drowned, an exposed Skelewag, and a roofed Skelewag at noon. The vanilla control ignited and lost health. The fish had zero fire ticks and 20 health, including after a save and restart. Putting ordinary fire at the exposed fish then produced 160 fire ticks and actual damage; the shaded fish remained healthy.

The previous, stock-packed native archive was `512756543ff0c7b494b50cf73d05e04e09378ed3a2873552bb980551c3cd383f`. The fixed archive `2b06fc4f13004a5de5484971f2d85bfb69c9c1d34e98329a5f2298d38adb4ad4` passed 45 XP checks and 13 daylight checks on the official Linux host/bot from `db18e26a` (engine `e6802932`). All 55 Alex’s Mobs unit tests passed. Both policies use existing interfaces. These tests do not establish full Skelewag or pack parity.
