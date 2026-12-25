# Banana Peel: floor support and contact

The [1.22.9 block](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/block/BlockBananaPeel.java#L15-L49) needs the outer rim of the floor's upper face. The whole face doesn't need to be filled; a center post alone isn't enough. The release defines a 4/16-high inset outline and a full-width, 9/16-high collision box. The old port used its outline for collision too.

With the previous package, a player clicked beside a cauldron and beside bare iron bars. Both peels appeared, and the marked stack fell from five to three. On a peel above a top slab, a dropped iron nugget settled at Y=186.25. The [Survival scenario](../../../tests/scenarios/alexs-mobs-banana-peel-support.txt) checks the actual server and a second boot:

- A cauldron rim and a top slab each accept and charge one peel. Iron bars and a bottom slab refuse without taking an item or dropping an extra one. The player retains three peels and their original custom data.
- The nugget now settles at Y=186.5625; a second nugget on plain stone rests at Y=185 in both builds. The generated Companion shape catalog keeps the inset outline but changes collision from that outline to the full 9/16 slab.
- Both valid peels and the player's stack survive restart. Replacing only the cauldron with iron bars removes its peel and produces exactly one dropped peel. The peel over the top slab remains.

The shared Rust helper is the existing Create cart-assembler rim check, moved out of Create without changing the algorithm. This adds no host hook or ABI field. The [Create control](../../../tests/scenarios/create-cart-assembler-rigid-support.txt) tests the same ring and refusal on real placed assemblers. This does not prove rendered Banana Peel art, a walking graphical client's view, or release friction.

On the isolated Linux host, the stock-packed Alex’s Mobs artifact `ca3dceaa96cd065921daf64a9caf29396fff6bc0468fd03c36720b9967c594ef` passed all 33 Banana Peel checks and all 43 existing Hummingbird Feeder placement checks. The independently packed Create control `5c5a019e4495b2020fb2ded35607804280f534f5e7e47543a606693f5be9dcb8` passed all 14 cart-assembler checks across restart. The Alex’s Mobs suite passed 55 unit tests; the focused Create rigid-rim unit test also passed. Host and bot: official ModdedMC `db18e26a`, engine `e6802932`.
