# An Enderman carrier is not necessarily an Enderman

The [1.22.9 Enderiophage](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityEnderiophage.java) treats actual Endermen specially when attacked, seeking an eye, feeding and dismounting. The [Alex’s Caves 2.0.2 Watcher](https://github.com/AlexModGuy/AlexsCaves/blob/94eeb0810c72eb6c06a7e308955ebda6da9c6f75/src/main/java/com/github/alexmodguy/alexscaves/server/entity/living/WatcherEntity.java) extends Monster directly. Its [native rules](../../alexscaves/entity-rules.json) use an Enderman as the carrier. The earlier phage code used that carrier as its identity in some paths and the registered mod kind in others.

The phage now uses the current registered kind where available and otherwise the native registry ID, consistently across those decisions. Nothing changes in the host, either carrier, or the foreign mods. This does not infer the Java superclass of an unknown third-party mob; a registered mod that genuinely subclasses EnderMan would need an explicit verified classification, not a guess based on appearance.

| Real server check | Before | After |
| --- | --- | --- |
| [Hit](../../../tests/scenarios/alexs-mobs-enderiophage-foreign-carrier.txt) a 20-HP phage for 9 points with an actual Watcher as the source | 16.5 HP left | 11 HP left |
| Same hit from a true Enderman; separate hit from a cow | 16.5; 11 | 16.5; 11 |
| [Feeding](../../../tests/scenarios/alexs-mobs-enderiophage-foreign-feeding.txt), with each phage mounted by command on a separate 1-HP actor | Watcher and true Enderman received blindness | Only the true Enderman received blindness; cow and Watcher did not |

The low-health fixture exercises the original bite branch without relying on an owner-specific damage rejection. It establishes the mounted interaction, not natural pursuit or the chance of later infection. The damage fixture checks three separately summoned registered phages and all three real damage sources. Neither fixture uses a renamed vanilla stand-in.

The public-source-only Linux pair used the same stock host (`acad8856…`) with no external assets. The Alex’s Mobs package changed from `2b4347047c1cf89ccf7cb30695a96fa53256d92f8961ca3349137f10eab7862e` to `cc5ad7fb4d495834693a87c3b5b97f0cb9b3b9affee3d4b8e9e14fe17579143e`; the Watcher package stayed at `cb4a6eff2bd51f60d7a661cdef7e2bb46419e0277fccba4ba8016b924c14b9a0`. In separate two-mod worlds the same change corrected the damage and low-health feeding behavior of an actual Legendary Monsters Endersent (`1c83a96c73350f91d9d40023d15cd0bb3bcba66385c1474a1232fc6232052bfa`). That second control verifies native identity, not the original 2.2.4 Endersent class hierarchy. No graphical or whole-pack result is implied.
