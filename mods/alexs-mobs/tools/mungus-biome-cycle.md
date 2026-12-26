# Mungus: stock biome conversion and reversion

## Release scope

Pinned Alex's Mobs 1.22.9 source: [`EntityMungus.java` at `4733c6f`](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityMungus.java), blob `a93050b7b522b589937112c1a440bc02d7b2ff5e10`.
- Lines 199–211: an eligible adult with at least five mushrooms and explosion enabled spreads on death tick 19.
- Lines 319–355: mode 2 replaces the containing section's biome palette; reversion samples the world's uncached noise biomes. [Stock config](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/config/AMConfig.java#L214-L220) maps a red mushroom to Mushroom Fields and Mycelium.
- Lines 171–185 and 372–378: an adult consumes one poisonous potato and reverts at 20 half-step swell updates, independently of a second death.

No new importer reader or runtime path is introduced: the scenario exercises the already authored `mungus.rs` (blob `229d3d0e153b5a4369a59cb82a774a9af6a73f78`), through the loaded-biome and death-tick interfaces.

## Native server receipt

**First run passed: 40 checks, two clean boots, exit 0.** New private survival world, seed 23410, simulation distance 4, only Alex's Mobs, default settings. Java loopback; no Bedrock listener, authentication, NetherNet, telemetry or updater. No upstream launch or graphical client.

1. Three separate loaded sections contained, respectively, a five-mushroom adult, a four-mushroom adult and a five-mushroom juvenile. The fixture seeds and reads back mushroom custody and age; the damage commands and death-clock steps are real. No sampled section was Mushroom Fields after death tick 18.
2. At tick 19, three interior sample positions in the adult's target section read Mushroom Fields. The two negative control sections and the section above stayed non-Mushroom Fields. All three death actors were removed normally; the positive biome readings survived a saved shutdown and restart.
3. A new adult received a real Survival main-hand poisonous potato click. The exact hotbar stack changed from two to one; the native reversion timer read 20. The sampled target positions were still Mushroom Fields after 19 more ticks and all switched away on tick 20; the three control samples stayed non-Mushroom Fields.

This proves the server biome outcome at the observed samples, not equality of every restored noise quart, block-spread odds, mushroom feeding, other config modes, restart during reversion, client biome display, or whole-mod/pack completion.

Build/runtime provenance:
- Exact mod source `92092ed847c8a2a1250d44a400dc6ddd5e80bcd2`; package SHA-256 `74d6bfb36c6b8531ec2c789b2978e67f0f818e8b7b02aa2b7261407ccf398f04`. No new build for this test-only change.
- First-party compatible released Linux pair `b44b8b55aeb14bdba4b1f1689ca9681ce610ffcd`, pinned engine `2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38`. Not a host built from the draft.
- `pack-dev`: `6d3902b2b35c62649deec22a011cdf6af1dfd4a9f6660af833ee1a4d983fc627`. `moddedmc-bot`: `7956383ed0f19e8c9ed94733f31cb0f927a977a80fc349e6f7959e924d5f500c`.
- Scenario SHA-256 `fd520bb9da1a0a9f1993966dafa4627eed665c0b059c549cc1a2a7b3aa9b8014`, raw scenario log `d57f91588fb6abd0844e71b9cbcc37f33cd02047cc79d00775cb97b304c210ab`, console receipt `08704a1031d14b053fbd2c342b8e1356b7da458f6a53981dfda7fa41851770d6`.

Replay `tests/scenarios/w1-alexs-mobs-mungus-biome-cycle.txt` with `scripts/scenario.ps1`, the pinned pair, the exact mod archive and a fresh isolated `-RunDir`. Use `-Seed 23410 -SimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -Keep -FailFast` and the loopback settings above. Logs, binaries and test worlds are not committed.
