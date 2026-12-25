# Tarantula Hawk: sting the species, not the carrier

In [the 1.22.9 Lobster](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityLobster.java#L108-L112), Lobster is an arthropod. Its cod network carrier is not. The [Hawk](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityTarantulaHawk.java) selects its sting duration from the target’s creature type. The [effect](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/effect/EffectDebilitatingSting.java) uses that same type when it deals damage. The native port now uses the same Alex’s Mobs species list for those two decisions and Bug Pheromones. For ordinary mobs, the host still decides.

With the official Linux host pinned to engine `e6802932`, a real retaliating Hawk’s Lobster sting had **574 ticks remaining** on the old pack and **2,374 ticks remaining** on the repaired pack, at the same observation point. Its ordinary cod sting remained in the 600-tick class. No test assigned a target or effect to make the Hawk sting.

A separate short-duration test gave the actual effect to equal-health subjects. At tick 24 the repaired Lobster and spider were both at 20 health; the cod and Banana Slug were at 17. When the sting expired only the arthropods died. An untreated Lobster stayed at 20. These tests isolate species and effect behavior; they do not certify brood spawning, burial or client animations.

### Check a second release without guessing its carrier

Run `python3 scripts/port_creature_type.py path/to/mod.jar` on a release you already have. A record means its registered factory and exact class bytes lead to a public instance getter that directly returns a known `MobType` field. It does not generate a native tag or change gameplay. Missing results mean the reader could not prove the type, not that the mob is nonarthropod. Indirect or obfuscated getters and substituted class definitions deliberately stay unclassified.

### A different mod's recruit is not an Alex’s Mobs arthropod

A real Tarantula Hawk retaliated against a native Recruits recruit on the stock Linux host. It applied its normal nonarthropod sting (597 ticks remaining); an independent, untouched recruit had no effect. Both exact recruit UUIDs and the Hawk survived a save and restart; the first recruit still had 597 ticks on the frozen reboot, and the other remained unaffected. No target or effect was set to produce the attack. [Two-mod fixture](../../../tests/scenarios/alexs-mobs-hawk-sting-recruit.txt).

All 18 checks passed with the public-source-only Hawk package `5ef4910d` and Recruits `c7d7a06c` (frozen Recruits build from `a7661d1b`) on the stock host pinned to `e6802932`. The draft's paired CI also builds both packages from its own tree to test this case. This is one actual foreign species with its ordinary carrier, not a general cross-mod taxonomy guarantee.
