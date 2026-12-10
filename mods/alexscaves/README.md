# Alex's Caves

Native port of [Alex's Caves 2.0.2](https://modrinth.com/version/lC8HHXOF), based on [the upstream Java source](https://github.com/AlexModGuy/AlexsCaves/tree/4718f4287c65b810aecb211789b45f54d405a94d). Port code is LGPL-3.0-only.

Galena and Packed Galena are registered with their upstream loot, crafting, smelting, and blasting recipes. Galena construction includes bricks, slabs, stairs, and connecting pillars with crafting-table recipes. Galena Iron Ore drops raw iron or the ore itself with Silk Touch and cooks into iron ingots in both furnaces. Raw Neodymium crafts the Energized Galena variants, which emit light at level five, and combines with iron ingots to make Neodymium Ingots. Nine ingots of either color compress into a light-emitting storage block and unpack into nine matching ingots. The survival scenarios supply terrain and raw Neodymium until Magnetic Caves generation is ported.

The packaged mod omits the original art. For local client testing, set `MODDEDMC_ASSET_JARS` to the path of your original `alexscaves-2.0.2.jar` before starting the server. Its SHA-256 is `131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0`.

Worn armor uses 26.3 equipment textures. Stage them from the same local JAR and pass the generated ZIP when packaging a local copy.

```powershell
py -3 scripts/stage-alexscaves-equipment-assets.py $releaseJar cache/alexscaves-equipment.zip
scripts/pack-mod.ps1 -Crate alexscaves -AssetPack cache/alexscaves-equipment.zip
```

To include Pewen and Thornwood sign art and the connected fixture models, stage the 2.0.2 and Minecraft 26.3 client assets into a local ZIP. Pass the equipment ZIP as the base pack for a single package with both sets of assets.

```powershell
py -3 scripts/stage-alexscaves-fixture-assets.py $releaseJar $javaClientJar cache/alexscaves-fixtures.zip --base-pack cache/alexscaves-equipment.zip
scripts/pack-mod.ps1 -Crate alexscaves -AssetPack cache/alexscaves-fixtures.zip
```

The original release's spawn eggs use the removed 1.20.1 two-layer vanilla egg template. Stage the original local client sprites with the exact release egg colors; no Minecraft artwork is committed. Without this optional local asset pack, eggs use the 26.3 stock carrier icon. The legacy special item renderers and Quarry's unresolved texture faces remain tracked in #2476.

```powershell
py -3 scripts/stage-alexscaves-legacy-assets.py $releaseJar $legacyClientJar cache/alexscaves-legacy.zip --base-pack cache/alexscaves-fixtures.zip
scripts/pack-mod.ps1 -Crate alexscaves -AssetPack cache/alexscaves-legacy.zip
```

Ferrouslime uses native flying navigation and the slime carrier. `tests/scenarios/alexscaves-ferrouslime.txt` checks dispenser spawning, airborne colony formation, conservation of head-derived maximum health through merge, restart and split, and absence of vanilla slime offspring. Stage its local layered model and particle definition on top of the legacy asset pack:

```powershell
py -3 scripts/stage-alexscaves-ferrouslime-assets.py $releaseJar cache/alexscaves-ferrouslime.zip --base-pack cache/alexscaves-legacy.zip
scripts/pack-mod.ps1 -Crate alexscaves -AssetPack cache/alexscaves-ferrouslime.zip
```

The native companion renders repeated heads, an emissive eye pass, the translucent gel shell and attack spikes from the server's saved colony state. The shell and spikes use the release vertex displacement formula. The first 55 heads retain their saved offsets; a compact seeded descriptor supplies up to 512 additional rendered heads without expanding the server's part sample. Above 567 heads, the render budget limits the visible geometry without changing gameplay head counts. `tests/client/alexscaves-ferrouslime-carrier.txt` checks the local release egg model and pickable scaled carrier bounds before and after restart. `tests/client/alexscaves-ferrouslime-large-colony.txt` checks a 100-head colony across attack, rest, resource reload and restart. `tests/client/alexscaves-discs.txt` checks both records' playback and retained jukebox content after reconnect.

Ferrouslime also emits translucent, magnetically attracted particles on local entity ticks and keeps a fixed 0.5-block shadow radius at every colony size. Its original particle definition uses the existing vanilla `generic_0` sprite; the staging script does not redistribute that sprite. `tests/client/alexscaves-ferrouslime-effects.txt` checks emissions and shadow geometry for 1, 3 and 100 heads at rest and during attacks, including reload, restart, concurrent colonies, death and carrier identity reuse.
