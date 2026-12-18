# Capsid: stock timing and music-disc tag bridge

[Alex’s Mobs 1.22.9](https://modrinth.com/mod/alexs-mobs/version/1.22.9) resolves its Capsid recipe against `minecraft:music_discs`. Its [pinned tag contribution](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f/src/main/resources/data/minecraft/tags/items/music_discs.json) is non-replacing and adds Daze and Thime. The target [generated item registry](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-data/src/generated/tag.rs#L9270-L9281) has the full base disc family as `c:music_discs`; the [creeper drop family](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-data/src/generated/tag.rs#L10160-L10169) is only its older subset. The old name is absent from the generated item tag definitions.

Keep the recipe, exact selection path, and overriding data-pack semantics. Add one nested, required target tag to the existing legacy contribution without replacing it or enumerating individual discs. The existing `port_tags.collect` recognizes that nested member and both original required members; `port_timed_inputs.family` still reports the same four recipe declarations. This does not create a global import heuristic.

The **first run** on original archive `3bddacff00a65509e3a1f8b784f8ddc12e12c870bbf8832e959d0d88a10f88bd` admitted and selected the larva/carver recipes, then stopped at the disc-13 interaction's failed recipe-selection assertion. The private synthetic Capsid record contains the untouched disc 13 with marker 263 and an empty saved recipe binding. No countdown/restart happened in that run; the failed log stays separate from the known old long-wait spatial failure.

The [data-only fix scenario](../../../tests/scenarios/w1-alexs-mobs-capsid-stock-disc-bridge.txt) first passed **53 successful runner checks, two boots, and clean exit** on the same compatible released b44/Pumpkin 2c3 pair. Disc 13 and the non-creeper-control Pigstep converted at tick 122, as did the 2-larva stack (one Mysterious Worm, exactly one tagged larva published Age 0 at the Capsid center). The remainder retained the same UUID across movement in the sealed arena and clean restart. The carver converted at tick 202. The diamond remained a non-match; single-unit inputs had no ground remainder, and outputs and custody survived a frozen reboot. The previous cod scenario provides its independent proof.

The candidate was a deterministic resource-only derivative of the verified Hopper package. All 624 other archive members, including the Linux library, manifest, and four recipe declarations were byte-identical; no host or native library was rebuilt. Both boots still had a resource-placeholder warning.

| Evidence | SHA-256 |
| --- | --- |
| First failing fixture | `d49142355f16103a0b54b381936e7d2574595e9723c6100ceca4f6d7082c77e4` |
| First failing raw log | `5926e09c47f7b0f51142803571ef9876e53cea22c6f728daf77646b1fd30e201` |
| First failing console | `b3e5ee129d751745f43bf55b18ee6dbbc10788e8fe5c1828278f265a91dde27c` |
| Fixed tag bytes | `fa596d4f0ac774d3326b5ad342bfb773ea84d48251cbb9fa816e983b3de82f42` |
| Fixed fixture | `e45e703983ff0c788f44cc573ca85655a18b7d50af885f076e6066e31e372194` |
| Fixed data-only archive | `d69d5b31d689a4a0127da61c21c423affcc75175130ebaa09d14bc9d6458d5c7` |
| Unchanged native binary | `6e20716465d792eb7838695f8cf77d661463092f9ed4e29645412a717f502e5d` |
| First fixed raw log | `2f5e4e219a6a922599bb92f4ccc68b4a0d95a202be2722d7d6da31285c1ad579` |
| First fixed console | `696341c8939503fa4f7412b5fcc033c8f274ae9264532b46608c07b1d824f279` |
| Immutable Java-only startup including NetherNet disabled | `5b8b417c5f348a93c1d261a0eca612f57d1b75e362114be2fda5902163008670` |

Reproduce via the shared scenario runner, one mod, `-Port 26267 -Seed 23410 -SimulationDistance 4 -Compression -NoCache -Keep -FailFast`. Use the [Hopper receipt](capsid-hopper-intake.md) for released binaries and native-package provenance. For this run Bedrock listen, online mode, auth and NetherNet were all explicitly off in the final generated TOML; no OIDC endpoint appeared in the raw log. Nothing here claims the source's [April Fools / one-percent sound and delay](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f/src/main/java/com/github/alexthe666/alexsmobs/tileentity/TileEntityCapsid.java#L107-L126), the repeated self-conversion cadence/animation, arbitrary upper containers, the Eye/rod spawn, graphical art, or crash recovery on this particular archive.
