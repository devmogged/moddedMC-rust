# Survival progression checks

Run from the repository root in PowerShell with Java 25 or later on PATH and an official Java 26.3 server bundler. Use the [pack build instructions](PACKS.md#packtoml) to package the native ports in [the BUJA manifest](../packs/buja/pack.toml) into one directory. `scripts/shared-server.ps1` provides the server and bot binaries. Build `moddedmc-harness` with `--profile pack` through `.wt/build.ps1` using the [explicit argument array](ENGINEERING-EXECUTION.md#4-one-validation-gate-per-worktree). Use the same profile for a server build that includes local engine changes.

```powershell
$binaries = & scripts\shared-server.ps1
$harness = 'N:\mmc-target\sol-survival\pack\moddedmc-harness.exe'
$env:MMC_CLIENT_WAIT = 'block'
./scripts/survival-playthrough.ps1 -Harness $harness -Subject "$binaries/pack-dev.exe" -Bot "$binaries/moddedmc-bot.exe" -ServerJar 'D:/minecraft/26.3/server.jar' -Mods 'cache/buja/mods' -Client
```

`-Mods` stages `.mmc` files on the subject. Each restart scenario checks its staged filenames and the host's total on **every boot** and rejects registration failures. This verifies the supplied directory, not that it contains the full BUJA manifest. Omit `-Mods` for a vanilla-mechanics baseline. Use `-Stage journey` to run the connected scenario by itself. `-Client` runs companion checks for the selected crafting, enchanting, End entry and dragon victory stages. Explicitly selecting the client-only `enchanting` stage requires `-Client`; the default headless suite skips it. Use `-RestartPort` and `-ClientPort` to reserve distinct game ports and their adjacent resource-pack ports for concurrent runs. `-KeepWorlds` preserves the headless world directories for investigation. Reports, fixture logs and input SHA-256 hashes are written under `run/survival-playthrough/`.

Client worlds and screenshots use the short `run/cl` directory for Windows save paths. Each report records the location of its screenshots. Use `-ClientRunRoot` to select a shorter absolute directory if your checkout is deeply nested.

With `-Mods`, the subject uses Java packet compression for large recipe books. Use a bot built from the same checkout. The differential and client harnesses allow up to ten minutes for the subject server to assemble the resource pack and boot.

The fresh-spawn scenario mines an oak log placed within the generated spawn area and checks that the bot still has it after restart. The headless suite covers spawn protection on fresh and administered servers, mining, crafting, sleeping, food and smelting, zombie melee, cow behavior around wheat, natural light and biome spawn checks, villager professions, trading and breeding, the first raid wave after reloading Raid Omen, basic redstone, respawning, smithing, the grindstone, the anvil, and brewing. With Corpse staged, the respawn stage exercises corpse recovery and retained history. The vanilla baseline checks ordinary inventory drops.

The `spawn-radius` differential checks the only dry landing column within radius one on both initial join and death respawn, including the near-world-border radius override. The `natural-crafting` stage uses the BUJA mod directory. Its seed 12345 route walks through the generated forest, collects scattered oak drops, and crafts a table, sticks, and a wooden pickaxe. The same player mines three cobblestone, climbs back to the table using mined dirt and spare planks, and crafts a stone pickaxe. All 33 packages loaded on each boot and the player retained the stone pickaxe after reconnecting. With `-Client`, the companion scenario exercises a controlled six-log shift-craft, table placement, and wooden pickaxe crafting across reconnect. The `nether-advancement` stage exercises the 6999/7000-block boundary, origin persistence and clearing, and the graphical advancement screen.

Acceptance on the engine revision `fc6d4d4fe` is recorded in [#2465](https://github.com/devmogged/moddedMC-rust/issues/2465). The 31-mod natural start and restart passed, the Java spawn differential had zero differences, and the Nether scenario passed all three boots. The real-client spawn and Nether scenarios passed 31 and 80 steps respectively. The 30-mod crafting run passed all 88 preceding checks including both pack reloads, crafting and reconnect, but its final strict render check failed on unrelated Lootr, Recruits and Siege Weapons models ([#2471](https://github.com/devmogged/moddedMC-rust/issues/2471)). A no-mod control passed all 90 steps, including the strict render check; it used the same crafting fixture with only the two `wait_resource_pack` commands changed to `required: false`. The committed modded fixture still requires a pack and retains the strict render assertion.

The native wall texture fix [#2494](https://github.com/devmogged/moddedMC-rust/pull/2494) and its source-built wall-package checks [#2479](https://github.com/devmogged/moddedMC-rust/issues/2479) are complete. With diagnostic item and wall art replacements, the original 30-mod crafting fixture passed 90/90, including strict render diagnostics. The separate [item icon regression](../tests/client/survival-pack-item-icons.txt), merged in [#2538](https://github.com/devmogged/moddedMC-rust/pull/2538), passed 149/149 with 28 verified package candidates and two diagnostic Lootr/Recruits archives. Both reloads had empty strict renderer error arrays, all 18 item icons were inspected before and after restart, and the logical item counts persisted. The exact diagnostic inputs, server hash and reports are recorded in #2471. These results establish the integration of the proposed presentation fixes; they do not accept the diagnostic archives as release packages.

For the final #2465/#2471 check, stage the same 30-package set with the corrected source-built Lootr and Recruits packages replacing the diagnostic archives. Record the source revisions and SHA-256 hashes for the packages and server, verify all 30 mods load on both boots, and run both unmodified real-client scenarios against the same inputs. For example, using the `$harness` and `$binaries` from above, with a verified package directory and reserved client port:

```powershell
$mods = 'cache/buja/mods'
& $harness client tests/client/survival-inventory-crafting.txt --subject "$binaries/pack-dev.exe" --subject-mods $mods --port 25651 --run-root run/cl --json
& $harness client tests/client/survival-pack-item-icons.txt --subject "$binaries/pack-dev.exe" --subject-mods $mods --port 25651 --run-root run/cl --json
```

Require both reports to pass, inspect the crafting and item screenshots, and check the strict renderer assertions without changing their scope.

The final source-built 30-mod acceptance passed with the scoped Lootr and Recruits corrections in [#2564](https://github.com/devmogged/moddedMC-rust/pull/2564). The crafting scenario passed 90/90 steps and the item icon scenario passed 149/149; all 30 mods loaded on each of the four server boots, and all three strict renderer assertions returned empty error arrays. Four screenshots were inspected, including the crafting outputs and all 18 item icons before and after reconnect. The verified default packages replaced the two diagnostic archives; the other 28 package hashes were unchanged. The exact package and DLL hashes, server hash, run identifiers and reports are recorded in [#2471](https://github.com/devmogged/moddedMC-rust/issues/2471) and [#2465](https://github.com/devmogged/moddedMC-rust/issues/2465). This acceptance covers the selected 30-mod configuration and the specified survival scenarios; it does not certify every mod's mechanics or the optional original-art package.

The `generated-village` stage locates a plains village and verifies that a resident retains its home POI after restart. The `raid-victory` stage loads a small Java 26.3 raid checkpoint with two Easy waves completed. The bot defeats the last wave, including its Ravager, then verifies Hero of the Village before and after restart.

The `raid-active-wave` stage restarts during the first Easy wave and checks that each original raider is restored once with the same raid ID and health. It clears waves two and three with player-attributed damage, verifies the Ravager in the last wave, and checks that Hero of the Village is awarded at victory and persists after a second restart. With `-Client`, the [graphical fixture](../tests/client/survival-raid-active-wave-restart.txt) captures the raid HUD through wave two. Both fixtures move the naturally spawned raiders inside the village radius before saving to account for normal distance-based removal. On root `6ed196664c` / engine `247b913c9`, the 30-mod headless run retained four original UUIDs and 96/96 health, reduced health to 72/96 after a kill, and advanced to six raiders with 144/144 health. The no-mod Java 26.3 client run passed 60/60, including the restored UUIDs and strict render diagnostics. Artifact identities and report paths for those runs are recorded in [#2179](https://github.com/devmogged/moddedMC-rust/issues/2179).

The extended three-wave scenario passed with the 32-package candidate on engine `7b3efd7e9`. It used a controlled arena, graceful restarts, and scripted damage. With all 33 packages, a Normal run finished five waves and verified the Pillager riding a Ravager in wave five. The `raid-hard-bonus` stage finishes eight Hard waves after drinking an Ominous Bottle II. It verifies the Evoker and Vindicator riders in the last two waves, checks that the wave-seven riders remain mounted after restart, and confirms Hero of the Village. The mount fix is in [mmc-engine #142](https://github.com/devmogged/mmc-engine/pull/142).

The [Mushroom Fields spawn distribution scenario](../tests/scenarios/survival-mushroom-spawn-distribution.txt) generates a uniform mycelium world with seed 12345, fixes the world spawn and the observation point at the origin, and uses view and simulation distance 8. It samples a 128-block radius after each of three independent 2,400-tick spawn windows, kills the sampled mobs between windows, and repeats after a cold restart. It counts native species by subtracting entities carrying the `data.moddedmc.mob` identity from the carrier counts; Mungus are counted separately by their exact logical identity. A known native cow verifies the measurement before the first natural-spawn window. The scenario requires at least one native Mooshroom herd in each boot and zero native cows, sheep, pigs, chickens, horses, donkeys, rabbits, zombies, skeletons, creepers, spiders, husks and slimes in the sampled windows. Random herd sizes are recorded, not required to match exactly.

Run this scenario on disposable worlds using the verified subject and bot from the same shared-server manifest, and on the official Java 26.3 reference. Reserve distinct ports and adjacent resource-pack ports. For example:

```powershell
$scenario = 'tests/scenarios/survival-mushroom-spawn-distribution.txt'
$common = @{ Scenario = $scenario; BotExe = "$binaries/moddedmc-bot.exe"; Seed = 12345;
    ViewDistance = 8; SimulationDistance = 8; Fresh = $true; Keep = $true;
    Compression = $true; NoCache = $true }
& scripts/scenario.ps1 @common -Exe "$binaries/pack-dev.exe" -RunDir run/e5-native -Port 28392
& scripts/scenario.ps1 @common -Exe "$binaries/pack-dev.exe" -RunDir run/e5-full -Port 28388 -ModsDirectory $mods
$java = (Get-Command java).Source
$jar = (Resolve-Path 'D:/minecraft/26.3/server.jar').Path
& scripts/scenario.ps1 @common -Exe $java -ExeArgs ('-Xmx3G -jar "'+$jar+'" nogui') -RunDir run/e5-java -Port 28390 -Vanilla -Benchmark
```

The raw `#..._cow_carrier` and `#..._mungus` scores distinguish custom spawns from vanilla cows. Issue [#3017](https://github.com/devmogged/moddedMC-rust/issues/3017) records the independently reproduced missing-path `execute unless data` defect; the spawn scenario uses positive identity matches for subtraction so that defect cannot erase native counts. This is controlled biome and restart evidence for [#2679](https://github.com/devmogged/moddedMC-rust/issues/2679) and [#2722](https://github.com/devmogged/moddedMC-rust/issues/2722), not acceptance of all spawn distributions, natural world generation, or client rendering.

On 2026-12-10 the unchanged tracked scenario passed with the official Java 26.3 server, the subject without mods, and the subject with all 33 verified BUJA archives. Each row is three separate snapshots, before and after cold restart:

| Runtime | Fresh native Mooshrooms | Restart native Mooshrooms | Mungus (fresh / restart) |
| --- | --- | --- | --- |
| Java 26.3 | 12, 12, 12 | 8, 12, 12 | 0, 0, 0 / 0, 0, 0 |
| Subject, no mods | 12, 12, 13 | 10, 12, 12 | 0, 0, 0 / 0, 0, 0 |
| Subject, 33 mods | 11, 12, 12 | 12, 0, 4 | 0, 0, 0 / 0, 11, 8 |

Every sampled non-Mooshroom native species was zero. All cow carriers in the modded run were positively identified as Mungus. Raw game-time endpoints advanced 2,400 ticks per subject window and 2,401 per Java window. The full pack loaded 33 mods in 4.8816471 s and 717.0312 ms across its two boots; all 33 source archive hashes remained unchanged. The published manifest `490ea8dc4d3dceb0` identifies source `679afe114161bccdb26738bc83bffbaebf532374`, server SHA-256 `CA252E7B64B21800CE504F50235AAB17CF49D381CA258BE894187D961B2F902D`, bot SHA-256 `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`. Java jar SHA-256 `D052F14D7A173734FBA553711E5B570162E2F2A313267EE31A21B975A679BE64`. This is evidence on that published build, not a rebuild of the newer main. The prior converted-biome experiment did not consistently reproduce a first-boot herd absence; the generated-biome control removes biome conversion and soil replacement as confounders. Raw logs, input hashes and the diagnostic variants (including the failed probes) are retained in `cache/handoffs/cos-2722-e5-distribution-evidence/` in the survival worktree. E5 remains open for additional biomes, spawn categories, dimensions and structure pools.

### Plains and Desert natural spawn pools

The [Plains](../tests/scenarios/survival-plains-spawn-distribution.txt) and [Desert](../tests/scenarios/survival-desert-spawn-distribution.txt) scenarios extend the controlled E5 comparison to 23 native entity types plus custom mobs. Each generates its own uniform biome (grass or sand at Y=-61), verifies cardinal biome and surface samples, and observes the same 128-block radius from a creative player at the origin. Run either scenario using the three commands above, replacing `$scenario` and choosing fresh distinct run directories. The observer is creative to prevent deaths from interrupting sampling; these are spawn-pool tests, not Survival combat tests.

Three 2,400-tick windows at noon and three at midnight start with cleared entities. The counter first verifies a known native cow; natural counts subtract only positively identified custom mob NBT. Both scenarios require the observed common native monsters to be present across the midnight windows, ordinary daylight monsters to be absent, and out-of-biome native species to be absent. The low-altitude flat worlds intentionally permit slimes during daylight. Plains additionally requires daytime livestock; Desert requires daytime rabbits and nighttime Husks. Camels, Parched and Zombie Horses are sampled explicitly without making rare rolls deterministic.

All six executions passed on 2026-12-10. The following are sums of three population snapshots per phase, not counts of unique spawning events:

| Biome / runtime | Day livestock or rabbits | Night Zombie | Husk | Skeleton | Parched | Creeper | Spider |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Plains / Java | 36 | 26 | 0 | 38 | 0 | 41 | 50 |
| Plains / native subject | 36 | 53 | 0 | 47 | 0 | 59 | 41 |
| Plains / 33-mod subject | 11 | 41 | 0 | 66 | 0 | 42 | 37 |
| Desert / Java | 36 | 5 | 21 | 26 | 33 | 47 | 52 |
| Desert / native subject | 34 | 8 | 39 | 29 | 33 | 51 | 48 |
| Desert / 33-mod subject | 8 | 10 | 21 | 20 | 35 | 41 | 45 |

Desert Parched were observed in every nighttime window on all three runtimes. Desert Camels were sampled on the subject (native 1,1,1; full pack 0,1,1 during daylight) but not in the Java windows. One Java Plains nighttime snapshot contained a Zombie Horse; none were observed on the subject. These rare-species samples are not sufficient to establish differences in their rates. The full pack shares native and custom spawn competition, so differing population counts do not by themselves establish incorrect spawn weights.

The fixtures use published shared-server manifest `490ea8dc4d3dceb0` (source `679afe114161bccdb26738bc83bffbaebf532374`), the same server, bot, Java jar and 33-package hashes as the Mushroom Fields test above. The subject advanced 2,400 ticks per window and Java 2,401; both full-pack boots loaded 33 mods (Plains 4.6517295 s, Desert 3.6525537 s). Tracked scenario SHA-256 at execution: Plains `E57803CB770F6793BDF430DE8730A471DAC6D35F4A09E21558D5301C066405E2`, Desert `B5803ECE049AF50E235B22454A9EC696549B8F3FF5EE590FF203740F657D98FD`. Raw per-species snapshots and input evidence are retained in the survival worktree at `cache/handoffs/cos-2722-e5-distribution-evidence/` (`plains-final-*.log`, `desert-final-*.log`). This is server-side eligibility and sampled population evidence on the recorded build; aquatic, ambient, additional dimension and structure spawn pools, broader behavior, and current-main runtime revalidation remain open in #2679 and #2722.

### Ocean, underground water and ambient spawn pools

The [ocean distribution scenario](../tests/scenarios/survival-ocean-spawn-distribution.txt) uses the normal Overworld noise generator with a fixed ocean biome and seed 12345. It verifies water at Y=59 and Y=62 and air above the surface at four cardinal points, before sampling a 128-block radius from a creative observer on a single glass block at (0.5, 64, 0.5). Run the three commands above with this scenario and fresh distinct run directories. It observes three independent 2,400-tick windows at fixed midnight, clearing entities with spawning disabled between windows and subtracting positively identified mod carriers. A tagged native cod verifies the counter and is removed before natural spawning.

The fixture requires positive aggregate cod, surface water creature (squid, dolphin or nautilus), glow squid and bat populations. It rejects native salmon, tropical fish, pufferfish, axolotls, turtles, cows, sheep and pigs in this ocean biome. Drowned, guardians, elder guardians and chickens are observations because local structures, cave conditions or jockeys can affect their presence. Rare individual species are not required in every window.

All three final executions passed on 2026-12-10. Sums of three population snapshots:

| Runtime | Cod | Squid | Dolphin | Nautilus | Glow squid | Bat | Drowned | Custom mobs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Java 26.3 | 61 | 3 | 3 | 11 | 18 | 45 | 1 | 0 |
| Native subject | 74 | 3 | 2 | 12 | 17 | 47 | 1 | 0 |
| 33-mod subject | 29 | 6 | 2 | 10 | 22 | 47 | 1 | 40 |

All four positive aggregate assertions and all strict absence assertions passed. Earlier noise-world runs without the additional ambient aggregate gates also passed (cod 71/69/34 and surface water creatures 16/20/17 for Java/native/full). The final subject tick endpoints advanced exactly 2,400 per window and Java 2,401. The full pack loaded 33 mods in 3.3440402 s, with all 33 archive hashes unchanged after execution. Modded counts include competition from custom mobs and are observations rather than exact spawn-rate parity.

Published shared manifest `51aee3f0db6e8165`, source `9cc093ee30731701c2511515d20084b6a1995058`, server SHA-256 `16103E480121285F09469FDD62D0920FB1F7CC2F771DB57BB3E6D8DDDCF4226D`, bot SHA-256 `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`, Java jar SHA-256 `D052F14D7A173734FBA553711E5B570162E2F2A313267EE31A21B975A679BE64`. Tracked final scenario SHA-256 `B6BF5F20717352361AE9271EBF1BF74C7889142A598B3209F51E279C3DD5272E`. Raw logs, both diagnostic versions, final scenario, dimension data and input hashes are retained in the survival worktree at `cache/handoffs/cos-2722-e5-distribution-evidence/` (`ocean-final-*.log`, `ocean-final-scenario.txt`, `ocean-server-manifest.json`, `ocean-mods.sha256`). This is server-side population evidence on the recorded published build, not a fresh build of later main or a graphical run. Warm and cold ocean species, other dimensions and structure pools, and mob behavior remain open for #2679 and #2722.

The preceding flat-water diagnostic exposed a distinct generator discrepancy ([#3043](https://github.com/devmogged/moddedMC-rust/issues/3043)): with the same water layer at Y=50..62, Java produced zero aquatic mobs across all three windows, whereas the subject produced 67 cod, 17 surface water creatures and 20 drowned. Java's `FlatLevelSource.getSeaLevel()` returns -63; the subject's world initialization falls back to dimension noise settings for a flat generator. The final control uses noise terrain to avoid that mismatch. Neither the flat-world issue nor exact spawn-rate parity is claimed fixed.

### Warm and cold ocean spawn pools

The [warm ocean](../tests/scenarios/survival-warm-ocean-spawn-distribution.txt) and [cold ocean](../tests/scenarios/survival-cold-ocean-spawn-distribution.txt) fixtures use the same noise-generator control, native counting check and three independent 2,400-tick windows. The official Java 26.3 biome data (`minecraft:gameplay/natural_mob_spawns`) defines pufferfish and tropical fish in warm oceans and cod and salmon in cold oceans. The cold ocean surface water pool contains squid and nautilus but no dolphin. Both scenarios require their two native fish types, surface water creatures, glow squid and bats in aggregate, and zero incompatible native species in every snapshot. Run the three commands above with either scenario and fresh distinct run directories.

All six executions passed on 2026-12-10. Sums of three population snapshots:

| Biome / runtime | Cod | Salmon | Pufferfish | Tropical fish | Squid | Dolphin | Nautilus | Glow squid | Bat | Drowned | Custom mobs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Warm / Java | 0 | 0 | 14 | 56 | 20 | 0 | 0 | 20 | 49 | 2 | 0 |
| Warm / native subject | 0 | 0 | 7 | 58 | 16 | 1 | 1 | 20 | 45 | 0 | 0 |
| Warm / 33-mod subject | 0 | 0 | 6 | 57 | 9 | 0 | 1 | 22 | 45 | 0 | 7 |
| Cold / Java | 44 | 24 | 0 | 0 | 13 | 0 | 4 | 22 | 45 | 1 | 0 |
| Cold / native subject | 56 | 12 | 0 | 0 | 15 | 0 | 3 | 18 | 45 | 1 | 0 |
| Cold / 33-mod subject | 38 | 26 | 0 | 0 | 6 | 0 | 1 | 19 | 45 | 1 | 11 |

All five positive aggregate checks and strict absence checks passed in each run. The individual warm-ocean dolphin and nautilus counts are small, and the Java snapshots do not establish their absence as a rule. Tick endpoints advanced 2,400 per subject window and 2,401 per Java window. Both full-pack runs loaded all 33 packages (warm 4.026287 s, cold 4.2070617 s), with all archive and binary hashes unchanged. The runtime manifest, server, bot, Java jar and archive hashes match the preceding ordinary-ocean control. Tracked scenario SHA-256: warm `C154D4EDD750876C0BF7AB0D7031D8234DFD141F2BF7E4C17C46D1F71C2A30CD`, cold `9BF507B49C52C0D2A92C417838094CBFC3C2E25E2626B9058408ED2EEEAB6F88`. Raw scenario and console logs, fixture copies and the official biome pool summary are retained in `cache/handoffs/cos-2722-e5-distribution-evidence/` (`warm-ocean-*`, `cold-ocean-*`, `ocean-temperature-results.jsonl`). This extends server-side eligibility coverage on the recorded build, not exact spawn-rate or graphical parity. Frozen oceans, other biome/dimension pools, structures and mob behaviors remain open.

### Nether Wastes and Warped Forest spawn pools

The [Nether Wastes](../tests/scenarios/survival-nether-wastes-spawn-distribution.txt) and [Warped Forest](../tests/scenarios/survival-warped-forest-spawn-distribution.txt) scenarios use the vanilla Nether noise settings with fixed biome sources and seed 12345. Four cardinal biome checks and a dimension-aware creative observer check precede the native counter control. Only the small glass observation chamber at (0.5, 64, 0.5) is constructed; the sampled terrain is generated. Commands explicitly target the Nether, and three independent 2,400-tick windows count native and custom entities separately within 128 blocks. Run the three commands above with either scenario and fresh distinct run directories.

The Java 26.3 biome pools include zombified piglins and piglins in Nether Wastes and endermen as the ordinary Warped Forest monster. Both include striders. The fixtures require the common native monster groups in aggregate, exclude hoglins and sampled overworld species, and additionally exclude piglins and ghasts in Warped Forest. Other Nether mobs are recorded rather than rejected because structures and secondary spawns can contribute to the population.

All six runs passed on 2026-12-10. Sums of three population snapshots:

| Biome / runtime | Zombified piglin | Piglin | Enderman | Ghast | Magma cube | Strider | Custom entities |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Wastes / Java | 182 | 30 | 0 | 0 | 2 | 32 | 0 |
| Wastes / native subject | 175 | 33 | 2 | 1 | 0 | 34 | 0 |
| Wastes / 33-mod subject | 193 | 10 | 0 | 2 | 0 | 21 | 7 |
| Warped / Java | 1 | 0 | 124 | 0 | 0 | 32 | 0 |
| Warped / native subject | 1 | 0 | 100 | 0 | 0 | 35 | 0 |
| Warped / 33-mod subject | 0 | 0 | 85 | 0 | 0 | 16 | 1,710 |

All native positive and absence assertions passed. Native striders were observed in every window on all three runtimes. No sampled hoglins, skeletons, blazes, wither skeletons, zombies, creepers, spiders, cows or bats occurred. The single native zombified piglin in Warped Forest occurred in both Java and native subject samples. The full-pack Warped Forest custom-entity counts (579, 572, 559) include 521/514/506 Alex's Mobs bone serpent body segments, 51/53/50 serpent heads, 7/5/2 warped toads and one laviathan in the third window. Thus the total is not a population of 1,710 independent mobs. The mod's source registers bone serpents in Nether biomes as monsters with a separate body chain; this does not establish Java-mod spawn-rate parity.

Both full-pack boots loaded all 33 archives (Wastes 4.2795317 s, Warped 4.6297781 s), with every source archive hash unchanged. Tick endpoints advanced 2,400 on the subject and 2,401 on Java. The subject manifest `51aee3f0db6e8165`, source, binary and Java jar hashes match the ordinary-ocean control. Tracked scenario SHA-256: Wastes `CFBF9E9E04A93E3EF1DF82A7A19621BEA02F660C5ADC4104C26C8562988BCCBF`, Warped `87E0DAE832B03A691D4722323C53F3904043F58CDA7DFE14585CD01D30A85E13`. Exact scenario, fixture, official biome pool summary, raw logs and logical custom-entity breakdown are retained at `cache/handoffs/cos-2722-e5-distribution-evidence/` (`nether-wastes-*`, `warped-forest-*`, `nether-distribution-results.jsonl`, `nether-java-pools.txt`). This is server-side population evidence on the recorded published build; the remaining Nether biomes, End, structure pools, broader behaviors and current-main runtime validation remain open.

### Crimson Forest, Soul Sand Valley and Basalt Deltas spawn pools

The [Crimson Forest](../tests/scenarios/survival-crimson-forest-spawn-distribution.txt), [Soul Sand Valley](../tests/scenarios/survival-soul-sand-valley-spawn-distribution.txt) and [Basalt Deltas](../tests/scenarios/survival-basalt-deltas-spawn-distribution.txt) scenarios use the same fixed-biome Nether noise control, dimension-aware observer and native counter checks. The Java 26.3 pools define piglins and hoglins in Crimson Forest, skeletons, ghasts and endermen in Soul Sand Valley, and magma cubes and ghasts in Basalt Deltas; all three contain striders. The scenarios require the common native groups (piglin and hoglin, skeleton, or magma cube respectively) across three independent windows and exclude incompatible native groups. Other possible secondary or structure spawns are observations.

All nine runs passed on 2026-12-10. Sums of three population snapshots:

| Biome / runtime | Zombified piglin | Piglin | Hoglin | Enderman | Skeleton | Ghast | Magma cube | Strider | Custom entities |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Crimson / Java | 21 | 114 | 79 | 0 | 0 | 0 | 0 | 39 | 0 |
| Crimson / native | 20 | 153 | 50 | 0 | 0 | 0 | 0 | 34 | 0 |
| Crimson / 33-mod | 19 | 73 | 43 | 0 | 0 | 0 | 0 | 29 | 109 |
| Soul Sand / Java | 2 | 0 | 0 | 2 | 92 | 1 | 0 | 12 | 0 |
| Soul Sand / native | 0 | 0 | 0 | 4 | 89 | 2 | 0 | 13 | 0 |
| Soul Sand / 33-mod | 0 | 0 | 0 | 2 | 76 | 3 | 0 | 10 | 175 |
| Basalt / Java | 0 | 0 | 0 | 0 | 0 | 3 | 211 | 28 | 0 |
| Basalt / native | 1 | 0 | 0 | 0 | 0 | 1 | 209 | 35 | 0 |
| Basalt / 33-mod | 0 | 0 | 0 | 0 | 0 | 0 | 141 | 27 | 73 |

All native presence/absence gates passed. Rare ghasts and zombified piglins are sampled observations, not guaranteed rates. The Crimson custom observations include 76 crimson mosquitoes, three bone serpent heads, 29 segments and one laviathan; Soul Sand includes 98 soul vultures, six heads and 71 segments; Basalt includes 69 straddlers, three laviathans and one stradpole. These totals separate custom identities from native counts and include body segments where applicable. The three full-pack boots loaded all 33 mods in 3.3878903 s, 3.4275456 s and 3.3743969 s respectively. All archive and binary hashes remained unchanged; subject tick windows advanced 2,400 and Java 2,401. The published runtime manifest `51aee3f0db6e8165` matches the preceding Nether comparison. Scenario SHA-256: Crimson `28E210F5DF6A4F63C10E786E7372E5050402969C6A608E55710ABF109D780472`, Soul Sand `16A5C5F43B99A3E6D2EB19174F87B1146667104E67F9F3065B85D37C79688DDB`, Basalt `11FD1B70045F9FEFA38AF48CC0FCA6153FAF5BDAE78E8F6C6F464CEAE9618240`. The survival worktree retains the nine raw scenario and console logs, fixture copies, Java pool summary, exact custom identities and results at `cache/handoffs/cos-2722-e5-distribution-evidence/` (`crimson-forest-*`, `soul-sand-valley-*`, `basalt-deltas-*`, `nether-variant-results.jsonl`, `nether-variant-java-pools.txt`, `nether-variant-logical-identities.txt`). All five Nether biomes now have sampled server-side distribution evidence; exact Java-mod rates, End and structure pools, wider behavior, fresh current-main runtime and graphical parity are not established by these runs.

### End Highlands spawn pool

The [End Highlands scenario](../tests/scenarios/survival-end-highlands-spawn-distribution.txt) uses vanilla End noise settings, a fixed highlands biome source, and seed 12345. It observes generated outer-island terrain at (2032.5, 80, -271.5), with four biome checks, a generated End Stone surface check, a native counter control and a small glass observer chamber. Three 2,400-tick windows clear custom entities and endermen but retain native shulkers and other generated structure entities. Run the same three comparison commands above with this scenario and fresh distinct run directories.

All three runs passed on 2026-12-10. Population snapshots within 128 blocks:

| Runtime | Native endermen | Native shulkers | Custom entities |
| --- | --- | --- | --- |
| Java 26.3 | 37, 38, 37 | 35, 35, 35 | 0, 0, 0 |
| Native subject | 60, 63, 63 | 12, 8, 8 | 0, 0, 0 |
| Full pack | 51, 52, 61 | 9, 8, 8 | 41, 42, 26 |

Every native enderman presence and incompatible native species exclusion gate passed. No native endermites were observed. The custom observations comprised 48 cosmic cod, 23 mimicubes, 33 choruslings, four endergrades and one cosmaw. The full pack loaded all 33 verified archives in 3.0192834 s. Subject tick windows advanced 2,400; Java advanced 2,401. Archive, server, bot and Java jar hashes were unchanged, matching runtime manifest `51aee3f0db6e8165`. Scenario SHA-256: `A1A32B6D6163482738768118F8E9B02F104153A543C88DC2E8B72CF842009513`. Raw logs and fixture copies are retained in `cache/handoffs/cos-2722-e5-distribution-evidence/` (`end-highlands-*`).

The shulker count difference is tracked separately in [#3058](https://github.com/devmogged/moddedMC-rust/issues/3058). A follow-up with the normal generated End, no biome override, natural spawning disabled, and the observer at (2032.5, 120, -271.5) found 35 shulkers initially on each runtime. After tagging them and sprinting 2,400 ticks, Java retained all 35 both locally and by dimension-wide tag count; the subject retained seven by both counts. Restart preserved the respective 35 and seven, and the generated Elytra item frame remained present on both. Every observed initial and surviving native shulker had 30 health. This isolates loss from the loaded population after generation, not a demonstrated cause of death or unload. Diagnostic scenario SHA-256 `482A39A4BCCB6D382A74D990EF98CD27D395448FE65CC587C28B64DCEEC1BC8B`, retained with raw logs as `end-city-diagnostic.txt`, `end-city-java.log` and `end-city-native.log` in the same evidence directory. Exact natural spawn rates, structure lifecycle parity, current-main runtime validation and graphical parity are not established. Other End biome pools, structure-specific populations and broader mob behavior remain open.

### Naturally generated Nether fortress spawn pool

The [fortress population scenario](../tests/scenarios/survival-fortress-spawn-distribution.txt) uses normal Nether generation, seed 12345, the located fortress at (112, 672), and its generated spawner block at (117, 75, 681). The creative observer is at (112.5, 100, 672.5), with view and simulation distance eight. No structure placement or biome override is used. Three independent 2,400-tick windows sample populations within 128 blocks, after a native wither-skeleton counter control. The generated spawner is left intact, so blaze counts cannot distinguish spawner output from natural spawning. Native wither skeletons demonstrate the structure-specific natural pool.

All three executions passed on 2026-12-10. Population snapshots:

| Runtime | Native wither skeletons | Native skeletons | Native blazes | Native zombified piglins | Native endermen | Custom entities |
| --- | --- | --- | --- | --- | --- | --- |
| Java 26.3 | 15, 6, 4 | 1, 0, 2 | 13, 4, 7 | 19, 35, 36 | 23, 35, 31 | 0, 0, 0 |
| Native subject | 7, 8, 1 | 2, 3, 3 | 11, 7, 9 | 23, 22, 30 | 26, 26, 26 | 0, 0, 0 |
| Full pack | 8, 10, 7 | 1, 4, 3 | 7, 7, 12 | 32, 22, 26 | 8, 9, 9 | 32, 58, 20 |

All wither-skeleton aggregate presence and incompatible native species exclusion gates passed; no sampled native zombies, creepers, cows or bats appeared. The full-pack custom observations included ten bone serpent heads, 83 segments, eleven crimson mosquitoes, four warped toads, one dropbear and one laviathan. The full pack loaded all 33 verified archives in 4.7205893 s; archive and binary hashes remained unchanged. Tick windows advanced 2,400 on the subject and 2,401 on Java. Runtime manifest `51aee3f0db6e8165` matches the preceding End comparison. Scenario SHA-256: `1C0BBA3E738A8A90A60FAAF9F17ECFFB191DD85938585E64B9FF85B78BF3D352`. Raw logs and the scenario copy are retained in `cache/handoffs/cos-2722-e5-distribution-evidence/` (`fortress-*`). These samples establish eligible native structure spawns, not exact spawn rates or structure layout parity; neighboring biome populations also contribute to the radius.

### Generated ocean monument and pillager outpost populations

The [monument population scenario](../tests/scenarios/survival-monument-spawn-distribution.txt) uses normal Overworld generation, seed 12345, the located monument at (1760, -1360), and a creative observer at (1760.5, 70, -1359.5). Both reference and subject found three generated Elder Guardians initially. Three 2,400-tick windows clear regular Guardians and positively identified custom entities while retaining Elder Guardians; surrounding populations are observations. Native Guardian aggregate presence is the required gate. All three runs passed on 2026-12-10:

| Runtime | Native Guardians | Elder Guardians | Salmon | Drowned | Custom entities |
| --- | --- | --- | --- | --- | --- |
| Java 26.3 | 26, 24, 35 | 3, 3, 3 | 24, 22, 20 | 4, 4, 4 | 0, 0, 0 |
| Native subject | 65, 57, 57 | 2, 2, 2 | 21, 20, 21 | 4, 4, 4 | 0, 0, 0 |
| Full pack | 5, 15, 9 | 2, 2, 2 | 19, 20, 18 | 5, 5, 5 | 10, 17, 17 |

The subject's Elder Guardian count drops from three to two despite no explicit Elder Guardian removal. This is tracked in [#3063](https://github.com/devmogged/moddedMC-rust/issues/3063), separately from the passing natural Guardian gate. The full pack loaded 33 packages in 5.4559677 s. Scenario SHA-256 `5AFD4C4679C80838C766C630621F0415F5377CFA7F8F45616675E33131146E4A`; exact scenario and logs retained as `monument-*` in the evidence directory.

The outpost diagnostic located the same structure at (272, -960) on Java and native Rust. The native counting control passed, followed by three population windows at (272.5, 90, -959.5). With ordinary advancing time, Java native Pillagers were 3/2/3, native subject 1/4/0, full pack 0/0/0. At fixed noon they were 4/3/1, 2/4/4, and 0/0/0. Both full-pack runs failed the strict positive aggregate gate, despite other hostile and custom mobs spawning. The reproducible discrepancy is [#3064](https://github.com/devmogged/moddedMC-rust/issues/3064); the failing scenarios and logs are retained as `outpost-*` and `outpost-noon-*` in `cache/handoffs/cos-2722-e5-distribution-evidence/`. The outpost fixture is diagnostic, not accepted full-pack coverage. The separate generated-structure location and roof probes are retained as `structure-locate-*` and `structure-probe-*`. All archive and runtime hashes were unchanged on manifest `51aee3f0db6e8165`. No exact spawn-rate or graphical parity is implied.

### Native ranged combat and Creeper detonation

The [Skeleton ranged](../tests/harness/survival-skeleton-ranged.txt) and [Creeper explosion](../tests/harness/survival-creeper-explosion.txt) differentials passed with Java 26.3 and the full 33-package subject. With spawning and natural regeneration disabled, a solid wall prevented Skeleton damage; after removal the player took damage on both runtimes (remaining health 17.199999 and 16.8). The Creeper detonated and was removed, the nearby dirt marker survived disabled mob griefing, and the player survived with reduced health. The remaining health was 11.841666 on Java and 18.505667 on the subject, a quantitative difference tracked in [#3068](https://github.com/devmogged/moddedMC-rust/issues/3068). These behavioral gates do not establish exact damage or fuse/AI timing parity. The first diagnostic incorrectly used Resistance V, which prevented damage on both runtimes; the final fixture uses Resistance III.

Run both stages with `scripts/survival-playthrough.ps1 -Stage skeleton-ranged,creeper-explosion` and the artifact arguments above. With `-Mods` and `-Client`, the Skeleton stage also runs the combined [native combat client fixture](../tests/client/survival-native-combat.txt). On 2026-12-10 it passed all 54 steps with the isolated Java 26.3 companion client and all 33 mods. The required pack reload completed; the native SkeletonRenderer and CreeperRenderer resolved without missing assets; strict renderer diagnostics returned an empty error list. All five framebuffer screenshots were inspected: wall blocking view at full health, exposed bow-carrying Skeleton, subsequent health reduction with the Skeleton still present, the Creeper in front of the player, and the empty arena with the dirt marker and reduced HUD health after detonation. The night lighting is intentional. This is subject-client acceptance of these encounters, not a reference-client pixel comparison.

The server and bot from published manifest `51aee3f0db6e8165`, Java jar, and all 33 archive hashes were unchanged; harness SHA-256 `53FB1C6C42AAA1EB16BC6D340CBF71C133397EE39217D842B9EBED83A3932FFA`. Scenario hashes: Skeleton `58B716D0DA8F7F576BC88CC2E95859AE849273C3F463D7B9781E9561E21F6CD9`, Creeper `C6486B732D95938FDD2A950F7A0E411DC1E24720521C770F6AF6791C1FCD2E43`, client `FE8263819070A611EB86F5673B34409E419FA5843D97267A913D189F790DC4D9`. Raw differential reports, both console logs, failed diagnostic, exact scenarios, client report and five screenshots are preserved in the survival worktree at `cache/handoffs/cos-2722-e5-distribution-evidence/` (`skeleton-ranged-*`, `creeper-*`, `native-combat-client/`). The client run directory was `run/cl-e5combat/701988403012afc24f3f0da1ac3c80a3/run-000001a25ff37885-f7cde81524f64b039514d11d4751ada5`.

The `redstone` differential compared ten snapshots as both repeaters switched on and off and the lamp turned off after its delay. The 32-package candidate matched Java 26.3 at every checkpoint.

The `observer-piston` stage compares the idle circuit, leading edge, moving piston and stone, retraction when the observer pulse ends, and settled circuit. The 33-package candidate matched the Java 26.3 blocks and live movement progress after [mmc-engine #143](https://github.com/devmogged/mmc-engine/pull/143). [mmc-engine #146](https://github.com/devmogged/mmc-engine/pull/146) matched the Java saved block state and facing fields and kept saves from older engine builds readable.

The original consecutive-save probe reproduced the second retraction snapshot difference (Java `0f`, subject `0.5f`) even though both live progress probes matched. A separate probe that first saved at the second retraction tick matched, and a probe that changed a distant support block in the same chunk between saves also matched. These controls distinguish a clean-chunk disk snapshot from the piston serializer: the Java save can retain the earlier snapshot when the chunk has not been marked dirty. The revised tracked fixture explicitly dirties that chunk before the second save, preserves both live progress assertions, and compares both freshly saved retraction snapshots. Its final full-pack differential passed with zero differences and zero allowed exceptions. The clean-chunk save-policy difference is recorded, not claimed to be identical.

The [interacting-circuits fixture](../tests/harness/redstone-interacting-circuits.txt) compares comparator subtraction feeding a delayed repeater and lamp (eleven snapshots), then repeater locking at both high and low inputs and unlocking in both directions (six snapshots). The initial strict full-pack run reported 34 differences, all at the same comparator block entity: Java `components={}` and `keepPacked=0b` are absent on the subject. No block states, output signal, or timing differed. The final fixture allows only those two metadata field paths in this single-comparator scenario, reports every occurrence and links the separate serializer issue [#3073](https://github.com/devmogged/moddedMC-rust/issues/3073). All seventeen snapshots passed with zero unallowed differences and 34 reported metadata exceptions.

Both final tests used all 33 verified packages with published runtime manifest `51aee3f0db6e8165` and Java 26.3, not a newly built current-main runtime. The final fixture SHA-256 values are `5627759A25B583C232A023D8AAD7C58C6C1CEE8908C3F313AA1E4BC25640BA45` (observer-piston) and `66424E36EE7322F1AD5703FE0902EE16F0E2DD2A96FC2156D451E051FF876596` (interacting circuits). The original strict reports, save-policy controls, final reports and fixture copies are retained in `cache/handoffs/cos-2722-e5-distribution-evidence/e7-redstone/`. These are headless functional comparisons, not additional graphical acceptance.

Nether fixtures check portal travel, Piglin bartering, rod and pearl loot, and Eye of Ender crafting. The bot retains a rod from a generated fortress spawner and a smithing template from a generated bastion treasure chest across restarts. Another fixture throws an Eye, inserts Eyes into the twelve naturally generated stronghold frames, enters the End and checks that the portal and player dimension persist. The End fixtures also compare dragon part damage against Java and check arena movement at simulation distance 3, restart during dragon death, XP, the exit portal, the egg, gateway travel, and Elytra pickup from a generated End ship with Shulkers. The client hits one crystal, restarts the server and reconnects to the same dragon with the crystal still gone.

The `shulker-combat` differential checks that a Shulker acquires a nearby Survival player and hits them with a bullet that damages them and applies Levitation.

The connected scenario keeps one Survival player and one world from the first harvested log through Nether entry, fortress loot, Eye crafting, the stronghold portal, dragon victory, the gateway opened by that victory, and Elytra pickup from an End ship. It restarts after entering the Nether, crafting the Eye, entering the End, taking the gateway and collecting the Elytra. It uses a placed log and Nether frame, supplied tools, fixed waypoints, and controlled encounters. The Eye made from the player's loot completes the generated stronghold portal. The planks crafted from the first log stay in the player's inventory through the final restart.

The connected scenario passed across six boots with the 32-package candidate on engine `7b3efd7e9`. The bot waited for Lootr's journaled Elytra drop to appear before approaching it, then retained the Elytra and the original planks after restart. This candidate excluded Waystones pending the host interface it requires. The supplied setups and fixed waypoints remain part of the scenario.

The same candidate passed natural crafting and the farmer trade across restart. The trade scenario waits until the bot sees the villager, receives the emerald in the merchant menu, and receives the six-bread output. The mining, zombie combat, spawn light and biome, villager breeding, brewing, smithing, grindstone, and anvil differentials also matched Java 26.3.

With the rebuilt Waystones archive and the host from [#2726](https://github.com/devmogged/moddedMC-rust/pull/2726), all 33 packages loaded on every boot of the six-boot connected scenario. Pack smoke, natural crafting, the three-wave Easy raid, the Nether travel advancement, the farmer trade, and all ten Java 26.3 repeater and lamp checkpoints also passed. The server and package hashes and the scope of the remaining natural exploration work are recorded in [#2722](https://github.com/devmogged/moddedMC-rust/issues/2722).

The same 33-package set passed the dynamic block-tag commands, the Recruits command permission check before and after operator promotion, and the Quark item-tag advancement and crafting checks. The latter fixture supplies prismarine through the normal cobblestone subgroup used by the packaged Quark release.

The native-fluid fixture from [#2780](https://github.com/devmogged/moddedMC-rust/pull/2780) also passed all three boots with 33 pack archives and the test fixture. The run used the in-flight Alex's Caves build recorded in [#1714](https://github.com/devmogged/moddedMC-rust/issues/1714). It verified player and dispenser buckets, direct placement and refusal, oil flow and draining, XP vaporization and persistence, and per-fluid entity physics.

## Natural ruined portal checkpoint

The continued seed-12345 world in #2722 preserves the original survivor and their death history. After normal respawn, the player walked back to the grave and recovered all ten original stacks using the owner-only, proximity-limited `/corpse_recover` interaction and its transfer button. Direct clicking of the corpse carrier was not established by that run. The player then traversed the generated terrain, excavated the buried portal approach with the recovered pickaxe, and opened the naturally generated Lootr chest at `(-4, 72, -286)`. No position teleport, item grant, or difficulty change was used in this continuation. The chest retained its original `minecraft:chests/ruined_portal` loot table; eight occupied slots were transferred into the player's inventory.

The [saved-world checkpoint scenario](../tests/scenarios/survival-ruined-portal-checkpoint.txt) is intentionally a continuation, not a fresh-world fixture. Run it using `scripts/scenario.ps1` with `-Keep -NoCache` against a copy of the preserved 33-package survivor world, without `-Fresh`. It checks the survivor's location, recovered tools and acquired loot, generated frame and chest, and empty previously looted slots. The checkpoint passed after restart, retaining two golden apples, sixteen iron nuggets, a fire charge, a lodestone and a clock as well as the original tools and materials. The stopped save is preserved in the survival worktree at `cache/handoffs/cos-2722-portal-save/`; all 36 world files were compared byte-for-byte by SHA-256 against the original. Its `world.sha256` and `mods.sha256` identify the save and all 33 archives. The original scenario log is also retained there.

The checkpoint server SHA-256 is `30833C4FF97B63A981BBE8403E3D668955F8AC2A2F7C884C4D6AD3E3D05E1333` (historical integrated pack, not a rebuild of current main). Its route and transfer logs are in the survival worktree's `cache/handoffs/cos-2722-*-bot.log` and `*-server.log`. The 33-package registration and saved-world checks used the compatible Caves archive from #2683. A fresh copy of the stopped backup was booted with the checkpoint scenario on 2026-12-09; all assertions passed with 33 mods loaded in 797.7835 ms. The replay log is `run/cos-2722-portal-replay/scenario.log`. This verifies the backup without mutating the original save.

The expanded checkpoint regression checks counts for all 15 retained inventory stacks and damage values of 6, 6 and 49 on the recovered iron, wooden and stone pickaxes, respectively. Independent copies of the original stopped save passed it on both the historical binary (`run/cos-2722-exact-historical-replay/scenario.log`, 33 mods in 484.5015 ms) and the integrated build from `fb689f36e3dc971c03146357a4734ccfe258272f` (base `d44f64613a`, Pumpkin `201c2b43c27db65ea06959e2734a5986a8b164d7`). The latter server SHA-256 is `F5980BD3ED76118A2C7D339D62BE261588807E95983271E3028C557A610D2CAB`; the locked pack-dev, bot and harness build succeeded. Its replay loaded 33 mods in 614.0734 ms and passed all checks (`run/cos-2722-currentbase-replay/scenario.log`). Neither replay changed the original backup.

The [direct recovery regression](../tests/scenarios/survival-ruined-portal-recovery.txt) supplements the historical proximity-command recovery. It must run against a disposable copy of the original stopped checkpoint: it prepares a platform above the ruin, changes the test player's respawn point and deliberately triggers another death. Stage the original 33 archives with only Corpse replaced by the source-built 1.1.22+26.3 release accepted in [#31](https://github.com/devmogged/moddedMC-rust/issues/31), SHA-256 `F2948151BE07F7C8551CBC71F53E02E28097FB3BD0384C0405A63C1D103F1FA7`. Run the scenario with `-Keep -NoCache -Compression` and without `-Fresh`, then run the checkpoint scenario against that recovered copy. The historical natural journey is not replayed by this controlled regression.

On the rebuilt server hash above, both recovery boots passed (33 mods in 587.6624 ms and 485.4601 ms). The survivor reached zero health, had an empty inventory and one body with no loose drops. After cold restart and normal respawn, the bot observed the carrier, selected it directly with `use-entity`, opened its menu and used the transfer button. The complete inventory SNBT before death and after transfer was identical, including all 15 stack positions, counts and components. The test returned the player to the original underground checkpoint; a third boot on a further copy passed the unchanged checkpoint regression with 33 mods in 398.1206 ms, including the emptied Lootr slots and pickaxe damage values. Logs: `run/cos-2722-recovery-regression/scenario.log` and `run/cos-2722-recovery-regression-post-restart/scenario.log`; the first is also retained as `cache/handoffs/cos-2722-recovery-regression.log`. All 33 input hashes are recorded in `cache/handoffs/cos-2722-recovery-regression.sha256`, and the other 32 archives match the original save's manifest. An earlier attempt (`run/cos-2722-direct-recovery-v1/scenario.log`) issued the death command immediately after teleport and observed no body and no empty inventory; matched minimal probes with a two-second settling interval passed on both the original and release Corpse archives. No Corpse upgrade defect was established. The original 36 world files and 33 archives were rehashed unchanged. This is headless direct-selection evidence on the actual saved player's equipment; the original historical recovery itself still used the proximity command. Separate real-client direct Corpse acceptance is recorded in #31.

Both headless scenarios now assert the complete fixed inventory SNBT directly, including all 15 slot positions, item IDs, counts and component maps, rather than relying on a later manual comparison. On server SHA-256 `C8FE0271AFCACD5527EDF50F04FE5E119A84F62223C6A59876CD5A2C53984481` (the integrated build described below; rebased onto `d2ea73ffa7`, with no engine, host, API, client or harness source differences from the build base `c7762b875b`), the strengthened recovery and checkpoint scenarios passed on one disposable copy with all 33 archives matching `cache/handoffs/cos-2722-recovery-regression.sha256`. Load times were 659.9737 ms, 464.6015 ms and 433.5939 ms across the three boots. The original inventory matched before death, after direct carrier recovery and after the final cold restart; the chest and all eight previously looted slots also passed. Retained logs: `cache/handoffs/cos-2722-exact-recovery-v2.log` and `cache/handoffs/cos-2722-exact-recovery-v2-restart.log`.

After main advanced to the parallel entity-ticking engine (`858d37b4706cb46bbf11c1c3b26be44191ca5b98`), a locked `cargo build --profile pack --locked -p pack-dev -p moddedmc-bot -p moddedmc-harness` succeeded in the assigned target on `95c4310a43153af489832810d345d5b00148a32c`, base `7d04ea6a2c`. Server SHA-256 `1E72C3ABF090790C16C229F167DC5244A9AD2AE744FB8695F17FECEF87C4DDF2`. Both strengthened headless scenarios passed on a new disposable original-save copy with the same 33 verified recovery archives; load times 735.8564 ms, 475.3795 ms and 458.7568 ms. The exact inventory, direct carrier recovery, location, chest and previously emptied slots passed after the engine change. Logs `cache/handoffs/cos-2722-engine-858d37b-recovery.log` and `cache/handoffs/cos-2722-engine-858d37b-checkpoint.log`. The original 36 world files and 33 archives rehashed unchanged. An additional attempt to run the existing `corpse-death-recovery.txt` real-client scenario on this engine with the 31-package diagnostic subset and release Corpse (`cache/handoffs/cos-2722-corpse-current-31.sha256`) was BLOCKED by the occupied graphical slot before any of its 63 steps ran; report `cache/handoffs/cos-2722-engine-858d37b-corpse-client.json`. This supplies no new graphical acceptance. The strict full-pack portal fixture remains pending #2832.

The published shared server was also verified on 2026-12-09 (main `f8a3401811`, manifest key `8f391195dae8cb00`, build commit `2f84567accab66b222a8c01d6e29afa937f9ea29`). All four build-input tree identities match main; server SHA-256 `30708E7B7771F8AF57EC51BBAA295671CA18899A20F5FBC5B76AE479363E6C56`, bot SHA-256 `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`. The unchanged checkpoint scenario passed on an independent copy with all 33 original archives (3.4574528 s load). A second independent copy, with the verified release Corpse substituted and all 33 recovery archive hashes checked, passed both recovery boots and the subsequent checkpoint restart (4.1200222 s, 525.374 ms, 787.1596 ms). The original 15 stack positions, counts and components, body persistence and direct recovery, survivor position, generated chest and eight emptied slots all passed. After all four boots the original 36 world files and 33 archives rehashed unchanged. Retained manifest and logs: `cache/handoffs/cos-2722-shared-8f391195-{manifest.json,checkpoint.log,recovery.log,recovery-restart.log}`. This verifies the shared server artifact; no new full-pack graphical acceptance is claimed.

After the recipe-selection and Curios host/API changes, the shared server rebuilt successfully at main `6e0484ca68be6e56f0c18883e4a107b57cf2f572`, Pumpkin `8307e7a98afa6e811db7b966220651f686073aaa`, manifest key `6fff0e3c5a695ba2`. The four build-input tree identities and both binary hashes were verified against the published manifest (server SHA-256 `6612DDE87400BAF7A4E5493E9C66B07BCFD27FFC02C3CE29C1178BF4F2F42F56`, bot SHA-256 `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`). The unchanged checkpoint on an independent original-save copy passed, with 33 mods loaded in 363.7486 ms. The two direct recovery boots on a second verified copy with release Corpse and the subsequent checkpoint all passed, with 33 mods loaded in 368.2902 ms, 340.2852 ms and 324.2553 ms. The exact 15-stack inventory, all damage values, saved carrier, direct transfer, survivor position, natural chest and eight previously looted slots passed. Rehashed all 36 original world files and 33 original archives unchanged. Manifest and logs: `cache/handoffs/cos-2722-shared-6fff0e3c-{manifest.json,checkpoint.log,recovery.log,recovery-restart.log}`. This is fresh server-side evidence; the full-pack graphical gate remains pending #2832.

The next attempt at the existing real-client Corpse regression acquired the graphical slot on that same `858d37b` build and 31-package diagnostic subset, but failed before corpse selection: 17 PASS, one FAIL, 45 NOT_RUN. The server acknowledged `Killed TestClient`, while the client reported no death screen after 60 client ticks. Run `run-000001a25b202b9c-577131cdef7d494587979414b86c27cb`, retained JSON `cache/handoffs/cos-2722-engine-858d37b-corpse-retry.json`. The original fixture issued the kill immediately after join, camera positioning and inventory setup. The engine's player damage path rejects damage while `has_client_loaded()` is false, and its `/kill` command returns a success message without checking the damage result. The failed run did not query server health or the carrier, so the readiness race remains a plausible cause rather than a confirmed engine defect.

The strengthened [Corpse client fixture](../tests/client/corpse-death-recovery.txt) adds chunk readiness, 80 client ticks of settling (longer than the engine's 60-tick load timeout), health before and after death, and a carrier-presence assertion. On the same engine/server and all 31 verified diagnostic archives, the identical disposable probe passed **71/71** on run `run-000001a25b40c337-4aee0addcea34ee28873fe5221cb2aa4`. Both boots loaded 31 mods (4.9592715 s and 374.6532 ms). Health changed from 20f to 0f; exactly one carrier was present; the real death screen, respawn, direct carrier selection, transfer, three marked diamonds, helmet damage 37, shield damage 11, reconnect persistence, 11 expiry smoke particles and carrier removal all passed. The strict renderer returned `errors: []`. The inspected 1280×720 screenshot showed the Corpse menu with the helmet, shield, three diamonds and transfer controls, with the player's inventory empty before transfer. Preserve the report, screenshot, two server logs and exact inputs under `cache/handoffs/cos-2722-corpse-settled-evidence/`. This is a passing 31-package graphical recovery control; the separate full 33-package portal rendering gate still depends on #2832.

The unchanged Corpse client fixture also ran with all 33 packages after the mounted-mesh renderer changes in main `d8cf08d366418bc6d7dce32cc5ae99b5ca3829a0` (shared manifest `adce8fcb2ea6f56e`, server SHA-256 `950AB044DD438B97840A55451C9F18F3921D4A93FFF9F01C192F1059D73A5C13`). All 33 refreshed archive hashes were checked, substituting only the previously verified Corpse release. Both boots loaded the exact 33-package roster (4.7469447 s and 500.3864 ms) and served resource pack SHA-1 `72e5f4d2165783dee69b692d23643a49f1a4a14f`. Run `run-000001a25c3f427c-9447f179d00f43ae9ce166ac2fcfd1c0` passed 69/71 steps: death screen, respawn, real carrier interaction and transfer, three marked diamonds, helmet and shield damage, reconnect persistence, 11 expiry smoke particles, carrier removal and the final closed screen. The inspected 1280×720 screenshot shows the helmet, shield, diamonds and transfer controls with an empty player inventory. The only failed step was the strict render diagnostic for the five existing missing model IDs in #2832; the final stop step was not run (harness exit 1). The report, both console logs, screenshot and input hashes are retained under `cache/handoffs/cos-2722-corpse-full33-adce8f-evidence/`. This adds full-pack gameplay and UI evidence for recovery, but does not replace strict graphical acceptance or replay the original survivor's exact inventory in a real client.

A fresh-world differential on the rebuilt server and the refreshed 33-package set also matched the generated chest's location and vanilla loot-table identity against stock Java 26.3 after a nearby player loaded the chunk. It found one frame-material discrepancy: Java generated crying obsidian at `(-5, 73, -286)`, while Pumpkin generated normal obsidian. Both corresponding block probes differed; the chest probe matched. The report is `run/cos-2722-natural-portal-player-java/scenario-vqBxp3/report.json`. This is tracked independently in [#2847](https://github.com/devmogged/moddedMC-rust/issues/2847); the checkpoint does not establish complete structure-generation parity. No-player probes had not established the subject's chest block entity, even after stepping 200 ticks.

The separate [real-client fixture](../tests/client/survival-generated-ruined-portal.txt) generates the same structure in a fresh world, exposes the buried approach, and uses a separate test player to open the chest before and after server restart. It is a focused presentation and persistence check, not a replay of the survivor's journey. Run it with the real-client harness and the combined BUJA candidate. The first complete interaction run `run-000001a259b5cdf7-8341657982624ba29c39ee7fd5ecd2a3` passed 36 steps, including both chest openings and position persistence, but the strict render diagnostic failed and the chest model was invisible in the inspected framebuffer. The 17 occupied menu slots were unchanged on restart. The 33-package candidate included stale item-model assets from previously corrected ports as well as additional fallback references.

The refreshed candidate at `cache/handoffs/cos-2722-client-refresh/` contains 33 packages; Lootr, Recruits and Siege Weapons were rebuilt, leaving only five observed missing model warnings (barrel, dispenser, sand, hanging lantern, yellow carpet), tracked separately in [#2832](https://github.com/devmogged/moddedMC-rust/issues/2832). The runs `run-000001a25a11baa2-375c11c63bd244aeb4ff13557b7d3957` and `run-000001a25a156d5f-7549edea8467488eae67db113d92b5d0` reached client join and resource reload but failed the camera step: the client fell to Y=66 and Y=59 respectively, even after the second run confirmed the exact solid floor and air cells on the server. The revised fixture places the test spawn in the target chunk and waits for terrain readiness before the underground camera.

The revised fixture ran on 2026-12-09 as `run-000001a25a25968e-da297526d81c4307b00a9ac2444b7407`, using the historical server hash above and the 33 archives listed in `cache/handoffs/cos-2722-client-refresh.sha256`. Both boots loaded all 33 mods (6.5846772 s and 585.1744 ms). The camera reached the exact underground position, the ray selected the generated Lootr chest, and both real-client menu openings passed. All 63 reported slots (19 occupied chest slots) were identical before and after restart, and the player position was retained at `(-3.5, 72, -284.5)`. The three 1280×720 framebuffers were inspected: the closed chest had its textured orange body and gold marker beside obsidian, and both menus showed the same loot and item icons. Terrain readiness reported no missing nearby chunks or pending sections. This resolves the earlier invisible-chest and camera failures. The report has 44 passed steps, one failed strict renderer assertion for the five unrelated model warnings in #2832, and one unrun stop step. Reports and screenshots are in `run/cl/d259d9eaf0c665cd675b4acc0d6a5073/`. Full client acceptance still requires the corrected source-built Alex's Mobs and Small Ships archives and an unchanged strict rerun on current main. Do not count this milestone as a completed natural journey to the End (#2683).

The attempt to run the unchanged client fixture on the rebuilt integrated executable returned BLOCKED before starting any step because the shared graphical slot was occupied (`run-000001a25a405569-08cb53713b9b465e81956df1160921f1`). It adds no visual acceptance evidence. The historical graphical results remain distinct from the rebuilt server's passing checkpoint replay.

A discriminating graphical control then passed all 46 steps on the rebuilt integrated executable (SHA-256 `F5980BD3ED76118A2C7D339D62BE261588807E95983271E3028C557A610D2CAB`). The branch was rebased onto `19e8c3581e`; the engine, host, API, harness, companion, testkit and scripts were unchanged from the recorded build. The control excluded only `alexs-mobs.mmc` and `small-ships.mmc`; each of the remaining 31 archives was byte-identical to the refreshed 33-package candidate. Both boots loaded all 31 mods (5.1292365 s and 380.9687 ms). The original, unmodified strict renderer assertion returned `errors: []`; all 63 slot records matched across restart, including ten occupied chest slots. All three framebuffers were inspected: the closed chest rendered with its orange body and golden claim marker, and the identical populated menus showed the expected item icons. The run was `run-000001a25a686695-c5ec5234b6744e32baf649aa96416b05`; retained report, screenshots and console logs are in `cache/handoffs/cos-2722-client-control-31-evidence/`, with exact inputs in `cache/handoffs/cos-2722-control-31.sha256`. The earlier 33-package evidence is also retained under `cache/handoffs/cos-2722-client-samechunk-evidence/`. This control isolates the resource diagnostics in #2832; it does not replace the required full 33-package strict acceptance run.

The graphical fixture now also shift-clicks all 27 chest slots after its first restart, asserts each is empty and the cursor is empty, and verifies the acquired inventory and emptied chest across a third boot. Because Lootr rolls private loot at runtime, run the report verifier after both client scenarios pass to compare all four 63-slot observations, aggregate observed item identity/count/damage across transfer, and compare the authoritative player inventory SNBT after transfer and restart. The verifier requires all 43 affected-model steps and all 151 portal steps to pass, both feeder display assertions, the full strict diagnostic scope since tick zero, the exact 33-package roster in all four server console logs, and the same generated resource pack SHA-1 on every boot. It does not exempt unrelated resource warnings. Retain the original logs in each report's `server/` directory or beside the archived report. Client-observed IDs may be vanilla carriers for logical mod items, so the server inventory comparison is also required. Record the source-built archive SHA-256 manifest separately and inspect the seven screenshots; equal generated resource pack hashes alone do not prove equal mod binaries or visual parity.

```powershell
powershell -NoProfile -File tests/client/check-survival-portal-report.ps1 -Report '<portal-run>/report.json' -ModelReport '<affected-model-run>/report.json'
```

The locked pack-dev/bot/harness build from `8b2e26c58bcd9bd548dd1454aaa9274d66abd289` (base `c7762b875b`, same Pumpkin pin) succeeded; server SHA-256 `C8FE0271AFCACD5527EDF50F04FE5E119A84F62223C6A59876CD5A2C53984481`. With the original refreshed 33 archives the expanded graphical run `run-000001a25a8b5c9f-98c3b80ecaf94984994f995acc973a34` passed 149 steps including all three boots (33 mods in 7.6264861 s, 795.9091 ms, 669.1016 ms), all loot transfers, all 27 empty chest slots and the empty cursor before and after restart. It failed only the unchanged strict renderer assertion on the five references in #2832; the stop step was not run. Independent report comparison confirmed both pairs of full menus matched across restart, all nine occupied chest stacks were conserved into seven player stacks by observed item/count/damage, and the server inventory SNBT matched exactly, including the logical Farmer's Delight golden knife. All five screenshots were inspected: textured marked chest, matching unopened loot, then empty chest and acquired loot icons in the player hotbar before and after restart. Evidence retained in `cache/handoffs/cos-2722-client-loot-fullpack-evidence/`.

On the same rebuilt server with the same 31-archive control, the expanded fixture passed **151/151** and the original loot-conservation checks passed: seven occupied chest stacks conserved into four player stacks, exact slot and server inventory equality across both restarts, strict `errors: []`. All three boots loaded 31 mods (7.2979297 s, 615.7598 ms, 454.1972 ms). The five screenshots were inspected and showed the chest and matching populated/emptied menus; all acquired item icons remained visible. Run `run-000001a25a8f989f-1476bf2c20b44f76a1ae6546d77399d2`, retained report/screenshots/consoles in `cache/handoffs/cos-2722-client-loot-control-31-evidence/`. Negative controls of the original verifier rejected the failing full-pack report, an added item count in both post-transfer menus, and a changed post-restart server inventory string. The strengthened verifier now rejects the genuine passing 31-package report at the roster check; the genuine full-pack report passes all three roster checks but still fails the strict rendering gate. Final full-pack acceptance still needs the two corrected source-built archives and a passing strict run plus report verifier on all 33 packages.

For #2832, run the focused [affected-model client regression](../tests/client/survival-pack-model-references.txt) on the same combined pack before the portal fixture. It verifies server item identities and client inventory counts for Gustmaker, Pocket Sand, Banana Peel, Dockyard and Hummingbird Feeder, captures their icons, places a standing and a hanging feeder, and requires a rendered standing display, no strict renderer errors and a rendered hanging display. Its negative control on engine `858d37b4706cb46bbf11c1c3b26be44191ca5b98` (server SHA-256 `1E72C3ABF090790C16C229F167DC5244A9AD2AE744FB8695F17FECEF87C4DDF2`) verified all 33 archive hashes and the exact boot roster (7.7573356 s). Run `run-000001a25b889cb1-ea608000c87b4aab9a3c452db7df9f50` passed 40 checks, failed the strict check on the five known model references, and skipped the final hanging-display assertion and stop. Both 1280×720 screenshots were inspected: the four affected item icons and hanging feeder rendered as purple-and-black missing models; the feeder item icon and standing feeder rendered normally. Retained report, screenshots, logs, scenario and hashes in `cache/handoffs/cos-2722-affected-models-negative-evidence/`. This is a verified failing regression, not corrected-art acceptance. The port owners must supply corrected source-built archives, then this fixture must pass and the screenshots must show actual models before the unchanged 151-step portal acceptance run.

The five invalid references were corrected in [#2920](https://github.com/devmogged/moddedMC-rust/pull/2920), merged as `f25adaac9936b406af93d7793a8a948303f004a8`. The two rebuilt source packages from main `61c55e7fec9886052862d209a612cae3f9cc6c7e` are Alex's Mobs SHA-256 `60F444D9228147D851AF25217D38522A4B727E4C613A42924FE5E68D116EE940` and Small Ships `080F7C02D547C808D62BA73D4564BF2BBD2D57B9950ED610CE6E2C4853AE397F`; the other 31 archive hashes match the previous refreshed set. The shared server manifest `d0ec349abc328511` identifies server SHA-256 `BEABBFC39C933BFA2605CFA1DF67068D01B9D1082DF09532AF4B5D192FF3B79C` and bot `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`. On those inputs, affected-model run `run-000001a25d1b89fe-abdc713246294151a1424a0813b13a4c` passed **43/43**, with the exact 33-mod roster (9.2867336 s), generated pack SHA-1 `536ffa342f545c81b19233e8ae2b74fbb51d2fa3`, both display assertions and strict `errors: []` since tick zero. Both screenshots were inspected: the inventory displayed dispenser, sand, yellow carpet, barrel and lantern fallback icons; the standing and hanging feeders displayed textured lantern geometry. No missing-model placeholder remained. These are valid fallback models, not original release artwork parity. Exact archive manifest, server manifest, report, console and screenshots are retained in `cache/handoffs/cos-2722-model-fix-f25adaac-evidence/`.

The first portal rerun with the corrected packages (`run-000001a25d52cf90-31c82bd22f84430c885274e1558c4299`) opened the natural chest twice and retained identical unopened contents, but failed the empty-inventory expectation after restart (44 PASS, one FAIL, 106 NOT_RUN). The rebuilt Alex's Mobs grants one Animal Dictionary on first join, confirmed by the exact server inventory SNBT and book carrier in hotbar slot 0 in both menu observations. The fixture now permits only an empty inventory or that exact gift before transfer. The report verifier includes any such starter stack in the observed item/count/damage conservation and additionally checks the logical dictionary ID, empty components, hotbar slot and retained count in the authoritative inventory. It still rejects arbitrary initial items, compares all four menus and the exact post-transfer inventory across restart, requires the exact roster and unchanged strict diagnostics. The failed report, two boot logs and three screenshots are preserved separately under `cos-2722-model-fix-f25adaac-evidence/portal-starter-negative/`.

The corrected fixture passed **151/151** in run `run-000001a25d56846f-350ff4fecc62483da3bc438b60476dca` on the same verified server and 33 archives. Its three boots loaded 33 mods in 7.1499617 s, 443.546 ms and 413.8531 ms. The combined report verifier exited 0 against the 43-step affected-model run: exact 33-package roster and identical resource pack SHA-1 `536ffa342f545c81b19233e8ae2b74fbb51d2fa3` on all four boots, both strict assertions `errors: []` from tick zero, all four 63-slot menus compared, six chest stacks plus one starter stack conserved into six player stacks. Two separate clocks merged; the golden boots, golden pickaxe, fire charge, flint and steel and original logical dictionary persisted with exact authoritative SNBT across the final cold restart. All five 1280×720 screenshots were inspected: the closed orange Lootr chest and gold marker are visible against obsidian, the two unopened menus match, and the final two menus show an empty chest with the same dictionary and acquired loot icons in the hotbar. The original report, three console logs and five screenshots are retained in `cache/handoffs/cos-2722-model-fix-f25adaac-evidence/portal/`; the same directory tree contains the model report and both inspected screenshots. This closes the strict combined graphical gate for the ruined-portal checkpoint on the recorded candidate; it does not complete the continuous End journey or the separate frame-material parity issue.

Separate synthetic verifier controls based on copies of the genuine passing report confirm that the empty starter inventory case still passes; replacing the authoritative dictionary with an ordinary book, increasing the acquired loot count in both final menus, and replacing the initial dictionary with an arbitrary diamond each fail. These controls are not new gameplay results and did not change either genuine report. They are retained under `cos-2722-model-fix-f25adaac-evidence/verifier-controls/`.

The full-pack Corpse client fixture also passed **71/71** on the corrected model candidate and shared server `d0ec349abc328511` (run `run-000001a25d5a0380-1d29c318cdd64d0bbfd36162282a8b72`). Only the previously verified Corpse release archive replaced its checkpoint version (SHA-256 `F2948151BE07F7C8551CBC71F53E02E28097FB3BD0384C0405A63C1D103F1FA7`); the other 32 archives were identical. Both boots loaded the exact 33-package roster (4.9671361 s and 344.6394 ms) and served the same pack SHA-1 as the model and portal runs. Real death, respawn, direct carrier use and transfer, marked diamonds and damaged equipment, reconnect persistence, expiry smoke and carrier removal all passed. The strict diagnostic returned `errors: []` since tick zero. The inspected screenshot shows the helmet, shield, three diamonds and transfer controls in the Corpse menu, with an empty player inventory. Report, both console logs, screenshot and exact archive manifest are retained under `cos-2722-model-fix-f25adaac-evidence/corpse/`. This is a separate controlled recovery fixture, complementing the preserved original survivor and its exact headless recovery replay.


## Natural portal repair preparation

Continuing the same stopped seed-12345 save for [#2683](https://github.com/devmogged/moddedMC-rust/issues/2683), a
read-only chunk survey confirmed the incomplete frame lies in the plane x=-5. The intact side is at z=-286,
y=71..75, and the bottom has normal obsidian at z=-285 and -284, y=71. The optional bottom corner at
z=-283 is crying obsidian. A minimal 2-by-3 opening requires five more normal obsidian blocks: the opposite
side at z=-283, y=72..74, and the top at z=-285 and -284, y=75. No lava or water was found in the surveyed
12-by-13-by-7 block volume. The first survey encountered an unloaded neighboring chunk; the second waited
for chunk data and completed all 1,092 probes. Logs and the block map are retained under
`cache/handoffs/cos-2683-nether-survey-*`.

The [bucket preparation scenario](../tests/scenarios/survival-ruined-portal-bucket.txt) continues this same
survivor at the chest. It crafts a table from four of the five retained oak planks, places it on the existing
stone floor at (-7, 72, -285), compresses nine of the sixteen looted iron nuggets into the third ingot, and
crafts one bucket. It verifies the bucket, seven remaining nuggets, one remaining oak plank, retained fire
charge and iron pickaxe, and unchanged survivor location, chest and obsidian after cold restart. All actions
are normal inventory clicks and block interaction; no grants, teleports, world edits or difficulty changes
are used.

Run on a disposable copy of the original stopped checkpoint with `-Keep -NoCache -Compression`, without
`-Fresh`. The scenario passed both boots on shared manifest `d0e55b1f37aea68a` (server SHA-256
`EA092F3834C5E0F284E26D28FFD472861879D070104DDDB2BC4089FE052C71D3`, bot
`ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`), loading all 33 original
archives in 387.1346 ms and 504.1725 ms. The passing log is
`run/cos-2683-nether-survey-ready/scenario.log`. The stopped post-craft save and the log are preserved
under `cache/handoffs/cos-2683-bucket-save/`; the new 36 world files and original 33 archives are
identified by SHA-256. All files in the original portal checkpoint and its archives were reverified unchanged.

This is server-side preparation and restart evidence, not a new graphical acceptance or successful Nether
entry. Continue from a copy of the bucket checkpoint, acquire the missing portal materials naturally, and
retain the same survivor and save through ignition and dimension travel. The broader E8 route remains open.

## Natural water collection

The same survivor continued from a hash-verified copy of the bucket checkpoint. A read-only conversion of
another copy of the generated terrain to Anvil identified a natural shore source at (-18, 62, -286). The
bot walked 28 waypoints to the bank at (-17, 63, -286), excavating eight stone blocks and one grass block
with its retained iron pickaxe. It selected the crafted bucket, aimed at the source and used the item,
then walked the same 28 waypoints back to the ruin. No teleport, inventory grant, world-edit command or
difficulty change was used. Health stayed at 14.333332 throughout; the authoritative inventory contained
one water bucket, eight additional cobblestone and one additional dirt, with iron pickaxe damage rising
from 6 to 15. The survivor saved at (-3.63119854570955, 72, -284.52736784823475).

The live trip loaded all 33 original archives in 5.2377885 s. The
[water checkpoint scenario](../tests/scenarios/survival-natural-water-checkpoint.txt) passed both cold
boots on an independent copy, loading 33 archives in 900.9689 ms and 359.6618 ms. It verifies the exact
15-stack authoritative inventory (slots, IDs, components and counts), water bucket, survivor position,
all nine excavated blocks, placed crafting table, original obsidian and generated Lootr chest. Use
`-Keep -NoCache -Compression` without `-Fresh`. The server manifest is `d0e55b1f37aea68a`; its engine,
API, workspace manifest and toolchain inputs match main `1f9d1fb7044ef71efbd682cc6b25595efdb9a70a`.
The server and bot hashes are the same as the bucket preparation above. The stopped continuation,
36 world-file hashes, 33 unchanged archive hashes, actual route and live logs are under
`cache/handoffs/cos-2683-water-save/`; the replay log is `run/cos-2683-water-replay/scenario.log`.
The original bucket checkpoint remains unchanged. This is server-side natural resource acquisition and
restart evidence, not a real-client visual acceptance. The next step is to acquire lava and cast the
five missing frame blocks before ignition and Nether travel.

## Natural iron and the second bucket

From the preserved water checkpoint, the original survivor excavated a four-step staircase and mined
three natural iron ore blocks at (-8, 68, -280), (-9, 67, -280), and (-9, 67, -279). The initial
inventory probe saw two raw iron before the last pickup; the stopped save held all three, confirmed
on reconnect. The survivor climbed the same stairs, crafted four dark oak planks from a retained log
and a furnace from eight cobblestone, and placed the furnace at (-8, 72, -283). A single immediate
server probe preceded the placement update; a read-only survey of the stopped save and subsequent
live checks confirmed the furnace. The first furnace interaction did not establish its menu before
the item clicks. From a slightly more distant position, explicit menu-slot readiness checks passed,
three raw iron smelted into three ingots, and the survivor crafted the second bucket in the original
crafting table. The water bucket, fire charge and all previous equipment were retained. No grants,
teleportation, world edits or difficulty changes were used.

The stopped save at (-3.617939951698963, 72, -284.48951818503554) retained exactly 18 inventory
stacks, including both buckets, 28 cobblestone, three netherrack, two dark oak planks and iron pickaxe
damage 35. Health remained 14.333332. The
[second-bucket checkpoint scenario](../tests/scenarios/survival-natural-second-bucket-checkpoint.txt)
passed both cold boots (33 original archives in 1.0531877 s and 390.924 ms) on an independent copy
with the same server/bot manifest d0e55b1f37aea68a as the water checkpoint. It checks exact inventory,
health, position, the three excavated ore blocks, placed furnace/table, original obsidian and Lootr
chest, and both client-observed bucket slots. Use the same replay flags as above. The stopped
continuation, all 36 world-file hashes, 33 identical archive hashes, live logs (including failed
probes), recovery scripts and passing replay log are preserved under
`cache/handoffs/cos-2683-second-bucket-save/`. The original water checkpoint was reverified
unchanged. This is headless gameplay and persistence evidence, not a fresh real-client graphical
acceptance or proof of Nether entry.

A read-only survey of the earlier terrain identified a natural lava source at (-9, 52, -273).
The planned staircase from the excavated iron vein to its bank (-9, 53, -274) has 15 additional
waypoints; the route is recorded in `cache/handoffs/cos-2683-lava-route.json`. Collection and
portal casting remain to be exercised on the continuing save.

## Natural lava collection

Continuing from the second-bucket checkpoint, the original survivor walked the existing iron
staircase and excavated toward the natural lava bank. The first descent stopped at (-7, 63, -276):
a live client survey showed solid custom block carriers where the offline Anvil survey reported
air. The survivor retained 14.333332 health and both buckets. The revised route avoids those
carriers, preserving solid floors and a reversible one-block staircase. The route was checked
against live floor readings before excavation and successfully traversed in both directions.

At the bank (-9, 53, -274), the survivor verified source lava at (-9, 52, -273) and filled the
crafted second bucket using normal item interaction. The survivor climbed back to the original
ruin at (-3.594129757946421, 72, -284.491633000332), with one water bucket, one lava bucket,
64 cobblestone, eight andesite, one coal, the retained fire charge and all original tools and
equipment. Health remained 14.333332. No grants, teleportation, world edits or difficulty
changes were used.

The [lava checkpoint scenario](../tests/scenarios/survival-natural-lava-checkpoint.txt) passed
both cold boots (all 33 original archives in 572.1834 ms and 356.5934 ms), with the exact 20-stack
inventory, both filled buckets, health, position, original ruin, furnace, crafting table and
excavated route samples. Use the same replay flags and shared server/bot manifest
d0e55b1f37aea68a as the earlier checkpoints. The stopped save, 36 world-file hashes, all 33
unchanged archive hashes, actual walking route, failed first descent and successful reroute
logs, scripts and replay log are preserved under `cache/handoffs/cos-2683-lava-save/`.
The earlier second-bucket checkpoint was reverified unchanged. This is headless gameplay and
persistence evidence; casting the missing frame blocks, lighting the portal and Nether entry
remain open.

## First natural portal frame cast

The same survivor's ruin has a usable obsidian pillar at x=-5, z=-286 and two intact bottom
blocks at y=71, z=-285/-284. A minimal two-by-three interior at x=-5, y=72..74,
z=-285..-284 needs five additional obsidian blocks; this checkpoint supplies the first at
(-5, 72, -283). It does not require mining the original crying obsidian.

On a disposable first attempt the bucket ray hit a mold wall, placed lava outside the cavity,
and killed the survivor. That attempt is not part of the continuous route. The unchanged
hash-verified lava checkpoint was copied again for a revised approach. The survivor excavated
nine stone blocks, retained a stone ledge one block above the casting cavity, and placed a
cobblestone retaining wall at (-5, 72, -284). From the elevated ledge, the normal bucket ray
reached the contained cavity. The survivor placed the collected source lava, placed water
above it, verified obsidian formation and collected the water again. Health stayed at 14.333332,
with the original tools, fire charge, one water bucket and one empty bucket retained. No grants,
teleportation, world edits or difficulty changes were used on the successful continuation.

The live trip used the same d0e55b1f37aea68a server/bot manifest as the lava checkpoint and
loaded all 33 original packages in 419.9844 ms. The stopped save at
(-3.5009099242588486, 73, -282.6645168910919) is preserved in
`cache/handoffs/cos-2683-cast-first-save/` with 36 world-file hashes, all 33 original archive
hashes, and both probe scripts/logs. The original lava checkpoint was reverified unchanged.

The [first-cast checkpoint scenario](../tests/scenarios/survival-natural-first-cast-checkpoint.txt)
passed two cold boots of an independent copy on shared manifest `2f170a892718afdd`, built from
`39a8ad71d164e9d34090b7b9bd86d22ee4fb2c40` (server SHA-256
`F6334EC00D9A3DB12008F7D5E1F5EB90BD106C07585313C88ABEAE665908DDF0`, bot
`ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`). The four build input
identities matched main and both binary hashes were verified. The two boots loaded 33 packages
in 4.6619641 s and 315.0611 ms. Exact 21-stack inventory, tool damage, both bucket slots,
health, position, cast block, dry cavity, original ruin and placed furnace/table passed.
Log: `run/cos-2683-cast-first-replay/scenario.log`. Use the earlier replay flags.
Four frame casts, removal of temporary mold blocks and buried interior obstructions, ignition,
Nether entry and real-client acceptance remain open. This is server-side gameplay and persistence
evidence, not acceptance of the complete portal or broader E8 journey.

## Natural portal completion and Nether arrival

The original survivor made four more trips to the generated lava pool using the existing
staircase. After removing the temporary first-cast wall, the survivor cast the other side
pillar at (-5, 73, -283) and (-5, 74, -283), then the two top blocks at (-5, 75, -284)
and (-5, 75, -285). Each successful cast used collected source lava and falling water from
an excavated ledge, with the water recovered using the original bucket. The additional lava
sources were (-9, 52, -272), (-10, 52, -272), (-11, 52, -272) and (-10, 52, -271).
The survivor repaired the excavated stair landing with acquired cobblestone before climbing
back. Earlier approach/placement probes and ray misses are preserved in the handoff logs;
the successful route used no item grants, teleport commands, world-edit commands or difficulty changes.

The four stopped cast checkpoints (`cache/handoffs/cos-2683-cast-{second,third,fourth,fifth}-save/`)
retain all 33 original archives and 36 world-file hashes each. Successful finishing boots loaded
the 33 packages in 5.1633354 s, 4.4743965 s, 4.5398796 s and 4.2660776 s, respectively.
All four casts and the completed ten-block minimum frame were verified with the original
survivor at 14.333332 health.

The survivor then mined two stone blocks obstructing the portal interior, verified all ten
required obsidian blocks, selected the fire charge looted from the generated ruined-portal chest,
and used it on the original bottom obsidian. All six z-axis Nether portal blocks formed at
x=-5, y=72..74, z=-285/-284. The original Lootr chest remained intact. The lit checkpoint
(`cache/handoffs/cos-2683-portal-lit-save/`, 42 world files) retains exactly 20 inventory stacks,
including water and empty buckets, 104 cobblestone, both golden apples and iron pickaxe damage 128.
The fire charge was consumed by the ignition. Its boot loaded all 33 original packages in
4.9271974 s. Health remained 14.333332.

From the lit checkpoint the bot walked into the portal using movement and collision physics;
the server transferred the same survivor to (-0.47791050048613215, 63, -35.27648988331307) in
the Nether and awarded `minecraft:story/enter_the_nether`. All 20 authoritative inventory stacks
were unchanged, including the three tool damage values. No direct teleport or inventory grant was
used. The arrival boot loaded all 33 packages in 4.1377101 s. The stopped arrival is preserved in
`cache/handoffs/cos-2683-nether-arrival-save/` with 46 world-file hashes, 33 original archive hashes,
the server manifest and live logs. The lit and prior cast checkpoints were reverified unchanged.

The [Nether entry checkpoint scenario](../tests/scenarios/survival-natural-nether-entry-checkpoint.txt)
repeated the movement and natural dimension transfer on an independent copy of the lit save,
then cold-restarted in the Nether. It passed every assertion, including all ten frame blocks,
all six portal blocks, original chest, pre-entry health and inventory, exact post-entry/restart
inventory, both buckets and Nether position. The two boots loaded all 33 packages in 3.0916467 s
and 348.3742 ms. The same shared binary manifest `2f170a892718afdd` was used; its build inputs
matched current main. Run with the earlier replay flags, port 28388, and the independent copy
of the lit save. Log: `run/cos-2683-natural-nether-replay/scenario.log`.

Health unexpectedly rose to 20 during both independent transfers. Saved player NBT confirmed
14 food and zero saturation before and after travel, and the live save retained the same food
exhaustion and tick timer. This is tracked separately in [#2968](https://github.com/devmogged/moddedMC-rust/issues/2968);
the replay does not make that refill an acceptance requirement. The evidence establishes natural
portal construction, ignition, transfer, advancement and inventory persistence, not full health
parity or new real-client visual acceptance. Continue from a copy of the preserved arrival save
for natural Nether exploration and the remaining #2683 route.

### Real-client portal casting and travel

The separate [portal interaction scenario](../tests/client/survival-natural-portal-interaction.txt)
reconstructs the successful nine-block frame and final casting cavity at the same coordinates
in an isolated client fixture. It gives the fixture player the two filled buckets, fire charge
and iron pickaxe; the acquisition and five casts on the continuous survivor are proven by
the live saves above, not by these setup commands. The fixture clears its volume before
building the frame, so it makes no fresh generated-structure parity claim.

Real 26.3 client use input places the water source, casts the final obsidian block with the
lava bucket and recovers the water. The source disappeared immediately, but flowing water
remained in the lower approach; the first otherwise successful cast run failed to settle
the lower camera while the fluid was still draining. The fixture now advances 200 ticks and
asserts the dry approach before the lower camera move. The player mines the last stone
obstruction, consumes the fire charge, verifies all six portal blocks, walks through the
portal, earns the Nether advancement and reconnects in the Nether. The water bucket, empty
bucket and iron pickaxe remain in their original hotbar slots across travel and reconnect.

Both the revised fixture on manifest `2f170a892718afdd` and the refreshed run on current-main
manifest `46f225197900ae81` passed **103/103**. The refreshed server was built from
`dda1f06b733ebd87d610a43029029098da6decdd`, SHA-256
`ADFD9D0EE8CB4DD87D2B6C776DBC2EF2C20D20D4FF1E6E0A73DE8E6F989D467E`, with all four
build-input identities matching main. Harness SHA-256
`53FB1C6C42AAA1EB16BC6D340CBF71C133397EE39217D842B9EBED83A3932FFA`. The same verified
33 original archives loaded on both refreshed boots in 7.8717528 s and 455.1611 ms; both
resource-pack reloads completed and the final strict renderer/reload diagnostic was empty
since tick zero. Run ID `run-000001a25e7869cf-b14ea82b27ef449782162172d9f9b033`.

All three refreshed 1280x720 screenshots were inspected: the dry completed obsidian frame
and recovered water bucket; the purple lit portal with portal particles and consumed charge
slot; the Nether portal view and green We Need to Go Deeper advancement with retained
buckets and pickaxe. Complete report, both console logs, three screenshots, scenario and
input manifests are preserved at `cache/handoffs/cos-2683-client-current-main-pass/`.
The earlier cast-only run and its flooded screenshot are retained at
`cache/handoffs/cos-2683-client-attempt4/`. This accepts the controlled real-client casting,
ignition and dimension interaction slice. The natural fortress, stronghold, dragon and
End-ship journey and the separate health-transfer discrepancy #2968 remain open.

### Natural gold armor and first Nether exploration

An unarmored continuation of the saved Nether arrival traversed 73 surveyed waypoints to
(-55.543968, 51, -53.500001). Health fell from 20 to 10 during the last segment; piglin anger
and hurt sounds were present in the transcript. A disposable copy of that injured checkpoint
was killed by a piglin before the golden apple finished. Neither death nor the injured branch
is used as the accepted continuation. Both runs and the intact earlier checkpoint are retained.

The alternate continuation of the same original survivor starts at the preserved lit portal
before entering the Nether. The survivor excavated the naturally generated gold block at
(-4, 69, -285), picked up the block, and climbed back via a revised staircase after the first
excavation removed its return support. It crafted nine gold ingots and a spare crafting table
from retained materials. After rejected placements, it used the original table at (-7, 72, -285)
to craft golden boots and a helmet. A premature menu close left the first helmet's five ingots
unspent; explicit slot acknowledgments and pickup completed the helmet on reconnect. The
authoritative inventory contains both equipped armor pieces (slots 100 and 103) and no gold
block or ingots. The survivor remained at 14.333332 health, retained two golden apples and
the original tools, and had iron pickaxe damage 141. No grants, teleport commands, world edits
or difficulty changes were used on this successful lineage.

The armored survivor walked into the original lit frame from the west side and arrived in
the Nether at (0.500068502412887, 63, -35.58606454935258), retaining all 23 exact inventory and
equipment stacks. Health again rose to 20 on transfer (#2968); this is not treated as accepted
health parity. The survivor then followed 90 live-surveyed waypoints using ordinary movement,
including the earlier injured waypoint and 16 additional cells. It arrived at
(-59.32940696857618, 49, -61.49864369397699) with unchanged inventory, armor and 20 health.
The path planner found no further open, solid-floor route making progress toward the fortress
at (-832, -608) within its local search radius; mining or a bridge is needed for the next leg.

The live equip, entry and walk boots used manifest `46f225197900ae81`, all 33 original archives
in 8.2708806 s, 7.4701499 s and 6.0715741 s. Preserved saves with world and archive SHA-256
manifests and live logs are `cache/handoffs/cos-2683-portal-gold-armor-save/` (42 world files),
`cos-2683-armored-nether-arrival-save/` and `cos-2683-armored-nether-walk-save/` (46 each).
The previous lit, arrival and armed arrival checkpoint bytes were verified unchanged.

The [armored entry scenario](../tests/scenarios/survival-natural-armored-nether-entry.txt)
walked through the lit portal and restarted on a verified copy of the armored Overworld save.
The [walk checkpoint scenario](../tests/scenarios/survival-natural-armored-nether-walk-checkpoint.txt)
verified the 90-waypoint endpoint across two independent cold boots. Both passed on refreshed
shared manifest `29e25968635ad221` (build `abf9da2692bd3bf27dc75316032f841cffbe1e4f`, server
SHA-256 `936A30F0706CC6E885AD9B77B8C05B1FE1CC58CFCEF822427231EA04AD40AB72`), with all four
build-input identities matching main. The entry boots loaded 33 archives in 3.6523415 s and
347.592 ms; the walk checkpoint boots in 4.0465468 s and 400.44 ms. Exact slots, item IDs,
counts, components including tool damage and both armor slots passed, as did the consumed
gold checks, position and dimension predicates. Logs: `run/cos-2683-armored-{entry,walk}-replay/scenario.log`.
Use the earlier replay flags and separate copies of the preserved saves. This is server-side
natural exploration evidence; the controlled graphical portal check has separately landed in
#2975. No new graphical armor or fortress acceptance is claimed.

### Natural Nether ridge detour

From the armored walk checkpoint, a local walk-and-mine search surveyed 6,398 cells
without finding a supported continuation from the lower ledge. Ordinary top-face and
side-face cobblestone placement on natural netherrack also left the target air and the
64-item selected stack unchanged on manifest `29e25968635ad221`. Both the wire and
server-side block queries confirmed the failure. The standing and sneaking controls
and exact artifact are recorded separately in #2988; neither the cause nor a Java
client comparison is established. Those disposable runs did not change the original save.

The same survivor retraced 37 waypoints to the higher fork at (-36, 61, -53).
A second search surveyed 4,960 cells and found an 18-waypoint northern ridge detour
without excavation. Ordinary movement reached (-37.48310822118257, 56,
-68.72441358808908) with 20 health, both equipped gold armor pieces and all 23 exact
inventory stacks unchanged. The live boot loaded all 33 original packages in
12.9478542 s on manifest `29e25968635ad221`. No grants, teleports, world edits or
difficulty changes were used.

The stopped continuation, 46 world-file hashes, 33 unchanged archive hashes, live
survey and route, scripts and transcripts are preserved at
`cache/handoffs/cos-2683-nether-high-route-save/`.

The [ridge route scenario](../tests/scenarios/survival-natural-nether-ridge-route.txt)
replays the actual 55-waypoint input sequence from a separate copy of
`cos-2683-armored-nether-walk-save/`, then cold-restarts at the new ridge endpoint.
The initial unpaced replay failed because it exceeded the server packet-rate limit;
its entity-count query also matched the wrong response format. The corrected
scenario paces the recorded input groups and requires the exact single-entity result.
Both bots and authoritative dimension/position checks passed, with 20 health and
exact inventory and armor at the start, fork, endpoint and restart. The endpoint
floor and headroom also passed before and after restart.

The successful paced replay used shared manifest `e4a217c2527b18c8` (build
`4965477c46d79353fed88f64b864e6b1936ab853`, server SHA-256
`A27B963EBCB2DA48A2214C38146489B3965ADC28D4C176B3F1C8ECE003765556`,
bot SHA-256 `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`).
Both boots loaded all 33 packages (4.6877757 s and 716.8261 ms). Use the earlier
replay flags and port 28388. Log:
`run/cos-2683-nether-ridge-paced-replay/scenario.log`.
This accepts the server-side detour, not graphical armor/bridge parity or arrival
at the fortress. Continue from a copy of the new ridge checkpoint.

### Northern ridge continuation

The direct westward continuation of the high checkpoint looped back to the
original lower ledge after 33 waypoints. All equipment survived, but that
disposable branch is not used as the accepted continuation.

From the preserved high checkpoint, the next route deliberately avoided the
lower ledge and explored north along supported natural terrain. The original
survivor traversed 42 waypoints to (-31.500002163378024, 57,
-92.73241912526606). Health remained 20 and all 23 exact inventory/equipment
stacks were unchanged, including the acquired gold armor and all three pickaxe
damage values. No blocks were mined or placed, and no grants, teleport commands
or world edits were used. The live boot loaded all 33 packages in 621.2359 ms.
The northern corridor ended at another local search boundary; the fortress
has not yet been reached.

The [northern corridor scenario](../tests/scenarios/survival-natural-nether-north-route.txt)
replays the actual movement from a verified copy of
`cos-2683-nether-high-route-save/`, then restarts at the exact new endpoint.
The first replay reproduced the endpoint and inventory on both boots but
failed a redundant server join announcement check because that announcement
preceded the bot join log on the second boot. The corrected fixture requires
the bot's join acknowledgment and authoritative player position, dimension,
health and inventory directly, independent of log arrival order.
All assertions then passed: both bots, exact endpoint, unchanged inventory,
equipped armor, 20 health, endpoint support and headroom, and cold restart.

Live and passing replay used shared manifest `490ea8dc4d3dceb0` (build
`679afe114161bccdb26738bc83bffbaebf532374`, server SHA-256
`CA252E7B64B21800CE504F50235AAB17CF49D381CA258BE894187D961B2F902D`,
bot SHA-256 `ED2E3A5717EA2E454637854972E136F4E182D6A70EB36D3DB10DCC8EDA8CF6D2`).
The replay boots loaded all 33 packages in 760.6409 ms and 592.7595 ms.
Use port 28388 and the earlier replay flags. The prior ridge scenario also
passed on this same build (6.6269217 s and 384.7872 ms for its two boots).
The new stopped checkpoint, 46 world hashes, 33 unchanged archive hashes,
all three live surveys, route plans, scripts and both replay logs are retained
at `cache/handoffs/cos-2683-nether-ridge-north-save/`. No new graphical
acceptance is claimed; continue from a copy of this northern checkpoint.

### Eastern high-ground excavation

The natural survivor continued from the northern checkpoint along a surveyed
eastern high-ground detour, reaching (-14.313969945482553, 65,
-119.5002013173482) after 150 waypoints and three ordinary iron-pickaxe digs:
(-7, 65, -102), (0, 60, -135), and (0, 61, -134). The route did not use
teleports, grants, world edits, or difficulty changes. Health remained 20;
both gold armor pieces remained equipped. The exact 23 stacks changed only
in iron-pickaxe damage (141 to 144) and collected netherrack (5 to 6).
All 33 original packages loaded in 7.0493701 s.

The [eastern checkpoint scenario](../tests/scenarios/survival-natural-nether-east-checkpoint.txt)
starts from a hash-verified copy of `cos-2683-nether-frontier-east-save/`.
It passed both cold boots (9.7054806 s and 507.4504 ms for all 33 packages),
requiring the exact live inventory, health 20, equipped armor, position in
the Nether, endpoint support/headroom, and all three excavated cells still
air. Both the live run and these boots used shared manifest
`490ea8dc4d3dceb0` with the server and bot hashes above. Use port 28388 and
the earlier replay flags; log `run/cos-2683-nether-east-checkpoint-replay/scenario.log`.

The full recorded movement replay is not accepted as a deterministic
scenario: its first attempt reproduced the endpoint, health, all three
digs, and their persistence, but collected three netherrack rather than one.
Its bounded-pickup rerun suffered fireball death and position drift in live
Nether conditions. Both discarded copies, their scenarios, and logs are
retained separately; the original northern and eastern checkpoints are
unchanged. This checkpoint test proves the saved live result, not reliable
open-loop traversal through hostile mobs. Continue with live feedback from
a copy of the eastern checkpoint, not either discarded replay.

The stopped original continuation, 46 world-file hashes, 33 original
package hashes, live transcript, 150-waypoint route, ten surveys and plans,
and replay evidence are in `cache/handoffs/cos-2683-nether-frontier-east-save/`.
The fortress, dragon, and End ships remain outstanding. Issue #2988 tracks
the bot's rejected natural placement; an isolated real 26.3 client succeeded
at ordinary top-face placement on prepared platforms in both dimensions
(44/45 diagnostic steps passed; launcher shutdown failed). This is not a
clean client-scenario acceptance or proof of natural bridging.

### Upper Nether ridge

The original eastern survivor used a route derived from its ten recorded
terrain surveys, with every support, headroom and excavation rechecked live.
Fifty ordinary movement waypoints climbed from Y65 to Y80, ending at
(13.62336036914422, 80, -133.49999539290275). Five netherrack blocks were
mined: (14,80,-134), (14,79,-134), (14,81,-134), (13,81,-134), and
(13,80,-134). Health remained 20 and both gold armor pieces remained equipped.
No grants, teleports, world edits or difficulty changes were used. The
live inventory query recorded ten netherrack (six before the route), and
both subsequent cold boots recorded eleven: all five mined blocks accounted
for, with no other inventory delta except iron-pickaxe damage 144 to 149.
The first checkpoint replay expected ten before the last pickup had settled;
both boots observed eleven. The corrected fixture asserts eleven exactly,
not a widened range, and passed from a separate verified original copy.

The [upper-ridge checkpoint](../tests/scenarios/survival-natural-nether-upper-ridge-checkpoint.txt)
passed two cold boots, requiring the exact 23 inventory/equipment stacks,
position, Nether dimension, 20 health, support and all five excavation
cells still air. Live and replay used the published shared manifest
`490ea8dc4d3dceb0`, server and bot hashes above, not a fresh main build.
All 33 packages loaded in 7.2207095 s live, then 498.6731 ms and 374.153 ms
on the final checkpoint boots. Fixture SHA-256
`282D3CE439E0D59EDE99D2821B75256972AD3AFC68DE482BC3B309F4BDBFA558`.
The 46 world hashes, 33 unchanged package hashes, live script/transcript,
path, failed exact-count diagnostic and final replay evidence are preserved
at `cache/handoffs/cos-2683-nether-upper-ridge-save/`; final replay log is
`run/cos-2683-nether-upper-ridge-checkpoint-final/scenario.log`. The earlier
eastern checkpoint remains byte-identical. This is a new higher supported
frontier, not arrival at the fortress or new graphical acceptance.

### Upper-west Nether corridor

The next live continuation used eight bounded terrain searches and
ordinary Survival movement/mining. It traveled 213 waypoints and mined
85 blocks, ending at (-66.29652065468885, 72, -228.45285245119433),
115.04 horizontal blocks closer to the located fortress at (-832, -608).
Health remained 20 and both gold armor pieces stayed equipped. The iron
pickaxe's damage rose from 149 to 234 (16 uses remain); netherrack rose
from eleven to ninety, and the player picked up two warped fungi, two
twisting vines and two warped roots. This is the observed inventory,
not an assertion that every dropped block was collected. No grants,
teleports, world edits or difficulty changes were used.

The [upper-west checkpoint](../tests/scenarios/survival-natural-nether-upper-west-checkpoint.txt)
passed two cold boots from a separately verified copy, asserting the
Nether position, 20 health, exact 27 inventory/equipment entries and all
85 excavated cells still air. All 33 original archive hashes match;
48 world-file hashes were recorded for the new stopped checkpoint. Live
and replay used manifest `490ea8dc4d3dceb0`, not a fresh main build.
All 33 packages loaded in 382.0452 ms live and 3.4996773 s and 382.5802 ms
on the replay boots. Fixture SHA-256
`8EFC160FD6221C20E1C2DB4160F4FD016CA673788EA184AE11FBF6B77D3AF2B4`.
The scripts, eight surveys and plans, transcript, path, and hashes are
preserved in `cache/handoffs/cos-2683-nether-upper-west-save/`; the replay
log is `run/cos-2683-nether-upper-west-checkpoint-replay/scenario.log`.
This is another verified intermediate frontier, not the fortress arrival
or a new graphical acceptance.

### Natural Nether tool replenishment

The survivor's retained iron pickaxe had only sixteen uses left after the
upper-west corridor. From a verified copy of that checkpoint, two ordinary
movement waypoints returned to (-65.49131991062804, 73, -229.55604296655508).
The retained crafting table was placed on natural warped nylium at
(-64,73,-230), then used to craft a new stone pickaxe. Exactly three acquired
cobblestone and two retained sticks were consumed; the original worn stone
and iron tools, both equipped gold armor pieces and all other inventory
entries were preserved. No grants, teleports, world edits or difficulty
changes were used. Health remained 20.

Earlier bot and actual Java companion client probes on published manifests
`490ea8dc4d3dceb0` and `51aee3f0db6e8165` observed air and an unchanged
table stack after placement. The actual client showed a predicted table
and empty hand in the framebuffer, but a cold restart confirmed air and
the original table stack. These failed diagnostics remain in #2988.
The successful run used the refreshed main-input manifest
`d8932ebf049d17de` (source `2457084c95a532e6121e090549684b00f555acd1`,
server SHA-256 `42A430A4ED054C8BE5390D794618386382F6215DF492CB7FE81AA541237FDABD`,
bot SHA-256 `B72D433BD23B4F1A67EC3C038828940901E6260FC440FAAE82E12217DABF147D`).
After a single placement packet, several authoritative and wire probes
initially observed air, then both observed the table within the 15-second
bounded window. The item was debited once. This establishes successful
placement and crafting on the refreshed artifact, not the exact cause of
older-manifest failures or matching vanilla acknowledgement latency.

The [toolmaking checkpoint](../tests/scenarios/survival-natural-nether-toolmaking-checkpoint.txt)
passed two cold boots from a separately hash-verified copy, with the exact
26 inventory/equipment entries, placed table, Nether location and health.
The live boot loaded all 33 original packages in 10.8187318 s; replay boots
loaded them in 7.1765909 s and 715.528 ms. Fixture SHA-256
`3173461113A4FB1D2D59C07A5DCB53CD57C84B927524511E7828BCBBC47F22C3`.
The stopped checkpoint, 48 world-file hashes, unchanged 33 archive hashes,
manifest, live script, result, transcript, exact scenario and replay evidence
are in `cache/handoffs/cos-2683-nether-toolmaking-current-save/`. The original
upper-west save remains byte-identical. This is intermediate natural
progression; the fortress and End route remain open.

An isolated Java 26.3 companion client subsequently joined a separate
copy of the pre-placement save under the original offline survivor name
and UUID, using the same machine-wide client slot and refreshed server.
Resource reload, actual top-face pick at distance 2.5677457, one use tap,
bounded authoritative placement, crafting screen, recipe result and
server-side inventory consumption passed. The three framebuffer captures
show the natural ledge before/after placement and the three cobblestone,
two sticks and stone-pickaxe result in the native crafting GUI. The strict
render assertion failed on eight missing vanilla model IDs from the
older five archives (Alex's Mobs, Small Ships, Lootr, Recruits and Siege
Weapons); this is not a new clean graphical acceptance. The source-fixed
archive set documented in #2832/#2471 differs in exactly those five hashes.
Both the failed strict report and the successful gameplay evidence are
preserved at `cache/handoffs/cos-2683-nether-real-toolmaking-current-save/`.
The real-client branch also incurred one damage point on each gold armor
piece and is not substituted for the separately verified bot checkpoint.

### Corrected pack migration and portable Nether tools

A stopped copy of the toolmaking checkpoint was upgraded by replacing
exactly five stale archives with the source-verified #2832/#2471 set:
Alex's Mobs, Small Ships, Lootr, Recruits and Siege Weapons. All 48 source
world-file hashes were verified before the first join; the other 28
archive hashes were identical. The isolated real companion client joined
as the original survivor, completed resource reload and terrain readiness,
and passed strict renderer diagnostics with an empty error list. The
initial inventory comparison detected one additional Animal Dictionary,
the configured UUID-tracked first-join award in Alex's Mobs
(`pack6n_items.rs::player_join`). The stopped migrated copy was preserved.

On a separately verified continuation of that migrated copy, the original
survivor rejoined with all 26 pre-migration entries and exactly one
dictionary. Ordinary crafting-table inventory actions consumed the two
retained dark-oak planks, both dark-oak logs and eighteen cobblestone.
The survivor crafted twelve sticks, consumed them in six new stone
pickaxes, and made a portable crafting table. All unrelated inventory,
the original equipped gold armor, and 20 health were retained. The final
inventory had 32 entries, including the six fresh picks, the previous
fresh pick and worn tools, one dictionary and a portable table. No grants,
teleports, world edits or difficulty changes were used.

The [portable tools checkpoint](../tests/scenarios/survival-natural-nether-portable-tools-checkpoint.txt)
passed both cold boots with exact 32-entry inventory and one dictionary.
The initial replay's support assertion expected warped nylium; an
independent server and wire probe showed the table still present above
netherrack. The revised fixture asserts that exact observed support and
retained table. The live craft and final replay used manifest
`d8932ebf049d17de` and the corrected 33 archive hashes; the live boot
loaded all 33 in 6.3747926 s and the two final boots in 3.2943772 s and
393.6237 ms. Fixture SHA-256
`2820617FF561E4D7727F894BD02B8A4545D288928C8BBD235015A70E2C5E6EC5`.
Both source saves remain unchanged. The stopped checkpoint, 48 world-file
hashes, 33 archive hashes, exact inventory, scripts, support probe and
final replay are in `cache/handoffs/cos-2683-nether-portable-tools-save/`.
The migration client's strict report is in
`cache/handoffs/cos-2683-nether-upgraded-toolmaking-initial-save/`.
The migration resource check was real-client verified; the six-pick and
portable-table crafting sequence was headless. This is intermediate
natural progression, not fortress or End arrival.

### Crimson forest recovery and sheltered weapon

From the verified portable-tools checkpoint, a broader supported-terrain
search admitted lower ledges and ordinary vegetation clearing. The survivor
advanced to `(-154.55296, 70, -244.22967)` without bridge placement, but took
four hits in the crimson forest, reducing health to 12.639999 and adding
four damage points to each equipped gold armor piece. The client log also
recorded Crimson Mosquito sounds; the individual damage sources were not
independently established. The injured save was stopped and preserved.
One remaining crimson-roots drop was picked up on the next join, then a
separate continuation consumed one of the two retained golden apples.
Five supported descending steps and nine ordinary excavations reached a
two-block-high rock shelter with three solid sides and a roof. Health
settled at 16.64 and food at 16; the other apple remained in inventory.

From that recovered save, two additional netherrack blocks were mined
to make a roofed crafting alcove. A normal hotbar swap, top-face click,
wire and authoritative block/inventory checks placed the portable table.
The acquired warped stem became four planks and eight sticks; two
cobblestone and one stick made a stone sword. The table was broken,
collected and returned to slot 27, the water bucket restored to slot 0,
and seven sticks retained. The resulting inventory exactly matched the
expected 37 entries, including all seven fresh picks, the worn stone pick,
one dictionary, the sword and the remaining apple. Health remained 16.64.
A read-only locate from this sheltered position confirmed the nearest
Nether fortress at `[-832, ~, -608]`, 768 blocks away.

The [sheltered weapon checkpoint](../tests/scenarios/survival-natural-nether-sheltered-weapon-checkpoint.txt)
passed two cold boots on manifest `d8932ebf049d17de` with the corrected
33 archive hashes, exact inventory and health, armor, position, and
the intact roofed alcove. The two boots loaded all 33 in 3.1156201 s and
329.8333 ms. Fixture SHA-256:
`EA805DCA2D8DE0DB31459531B1A48956E3FCA2C3654AC0DB6D96ADD238212240`.
The stopped save, 51 world-file hashes, archive hashes, live script,
result, server manifest and replay are preserved in
`cache/handoffs/cos-2683-nether-sheltered-weapon-save/`. The earlier
injured, pickup and recovered checkpoints remain unchanged. These
headless survival actions do not yet establish fortress or End arrival.

### Covered Nether advance

The recovered survivor continued through naturally generated rock using
only ordinary mining, movement and hotbar actions. The planner required a
solid floor, roof and both side walls, rechecking the shell against live
block observations. Fourteen bounded searches advanced through 259
waypoints and 535 excavated blocks to (-374.40692, 73, -272.48188),
201.388 blocks closer to the located fortress. Five normal inventory
swaps moved the acquired replacement picks into the active hotbar.
Health remained 16.64 and food 16, with the remaining apple, sword,
portable table and both gold armor pieces retained. No grants, teleports,
world edits, difficulty changes or bridge placements were used.

The [covered advance checkpoint](../tests/scenarios/survival-natural-nether-sheltered-advance-checkpoint.txt)
passed two cold boots from an independently hash-verified copy, checking
the exact 38 inventory/equipment entries, health, position, Nether
dimension and all 535 excavated cells. Both boots loaded all 33 corrected
archives (3.4779571 s and 330.5411 ms) using manifest `d8932ebf049d17de`.
Fixture SHA-256 `6AD88B153F4E2E117542CD8072D7DCBA724B8272B40F6675FB35843A422C271A`.
The stopped save, 52 world hashes, 33 unchanged archive hashes, live
script, result, path, shell observations, plans, surveys and replay log
are preserved in `cache/handoffs/cos-2683-nether-sheltered-advance-save/`.
The source shelter checkpoint remains unchanged. This is an intermediate
headless natural-route checkpoint; fortress and End arrival remain open.

### High shelter and tool replenishment

The covered passage ended at a natural cavity. A stricter continuation
could not find a covered neighbor; its source was preserved. The same
survivor backtracked nine ordinary waypoints and ascended to Y87 through
nineteen covered waypoints and 52 excavations. Four worn stone picks
broke normally after eleven further uses each. The total remaining stone
durability fell from 452 to 400, exactly accounting for the excavation.
Health and food remained 16.64 and 16.

The first retool attempt found one additional netherrack on reconnect.
The stopped player NBT confirmed the exact inventory with that one
remaining drop collected, unchanged health and position. From that
verified copy, one further ordinary backtrack and two netherrack
excavations opened a sheltered crafting alcove. Two retained crimson
stems yielded eight planks and sixteen sticks. Twelve retained
cobblestone and eight sticks made four fresh stone picks. The table
was placed, used, broken, collected and returned to its original slot.
The survivor retained fifteen sticks and 922 stone-pick mining uses,
both gold armor pieces, the sword and the remaining golden apple.
No grants, teleports or world edits were used.

The [high retool checkpoint](../tests/scenarios/survival-natural-nether-high-retool-final-checkpoint.txt)
passed both cold boots with the exact 38 inventory/equipment entries,
health, Nether location (-370.50287, 87, -279.70389), and all 54
excavations from the ascent and crafting alcove. Both boots loaded
all 33 corrected packages in 2.9746822 s and 357.5708 ms, on manifest
`d8932ebf049d17de`. Fixture SHA-256
`8EFB31EE418940315FDDBC13F2EC9F10F731045107E978EF335D7E292F3EEA2E`.
The stopped checkpoint, 52 world hashes, 33 archive hashes and exact
replay are preserved in
`cache/handoffs/cos-2683-nether-high-retool-final-save/`; the ascent and
late-pickup diagnostics remain in their separately preserved source saves.
This is headless intermediate progression, with fortress arrival and
the End still outstanding.

### Upper Nether layer

The same retooled survivor climbed through covered rock from Y87 to Y111,
then proceeded west and north on that level. Ten bounded terrain plans
produced 238 ordinary waypoints and 500 excavations. Four stone picks
were consumed at their normal durability limits, leaving 422 mining
uses from the original 922. The endpoint (-553.41292, 111, -328.49242)
is 171.72 horizontal blocks closer to the located fortress. Health
remained 16.64 and food 16; the sword, portable table, fifteen sticks,
remaining apple and both gold armor pieces were preserved.

The [upper layer checkpoint](../tests/scenarios/survival-natural-nether-upper-layer-checkpoint.txt)
passed two cold boots with the exact 38 inventory/equipment entries,
position, health, Nether dimension and all 500 excavated cells. The
corrected 33 archives loaded in 3.4448507 s and 439.6948 ms on manifest
`d8932ebf049d17de`. Fixture SHA-256
`84867E419EB147059656EB9C32E2158B337A32AA11E9E119EA91AF80C5477637`.
The stopped checkpoint, 52 verified world hashes, unchanged 33 archive
hashes, route, surveys, tool transitions, and replay log are in
`cache/handoffs/cos-2683-nether-upper-layer-save/`. No grants, teleports,
world edits or difficulty changes were used. Fortress arrival and End
progression still require natural-route and real-client evidence.

### Continued upper Nether corridor

The same survivor resumed the immutable upper-layer save and advanced
through three bounded, roofed corridor plans at Y111. Ordinary movement
and excavation produced 74 waypoints and 148 mined blocks; the worn
stone pick broke at its 131-use durability limit, and one acquired
replacement was selected through the inventory. The remaining mining
budget is 274 stone-pick uses (422 minus 148). Health and food remained
16.64 and 16. The endpoint (-590.41288, 111, -365.49244) is another
52.33 horizontal blocks closer to the located fortress.

The [upper corridor checkpoint](../tests/scenarios/survival-natural-nether-upper-corridor-checkpoint.txt)
passed two cold boots, checking all 38 inventory/equipment entries,
the Nether position, health and all 148 excavated cells. The 33 corrected
archives loaded in 5.4322106 s and 525.3469 ms using published manifest
`d8932ebf049d17de` (source `2457084c95a532e6121e090549684b00f555acd1`,
not a fresh build of the later main). Fixture SHA-256
`C5792AC491CA9514A50CF79278087D13E0F0100CC58AFE2E6CAD8DD2AA982F4E`.
The stopped save, 52 world hashes, 33 unchanged archive hashes, exact
route, surveys, tool transitions and replay log are preserved at
`cache/handoffs/cos-2683-nether-upper-corridor-save/`. The source save
rehashes unchanged. This remains headless intermediate progression;
no fortress arrival, new graphical acceptance or End completion is claimed.

### Retool away from loose Nether drops

Two earlier retool attempts hit an unexpected netherrack cursor stack while
the crafting menu was open beside loose drops ([#3111](https://github.com/devmogged/moddedMC-rust/issues/3111)).
Read-only inspection of the stopped player NBT showed both had actually
crafted two valid picks, with six cobblestone and four sticks consumed;
the cursor error alone does not establish an item loss or duplication.
These failed attempts were not adopted as the continuation.

The survivor resumed the immutable corridor save, remained in shelter until
the 22 nearby item entities expired naturally, discarded seven full
netherrack stacks using ordinary inventory actions, and walked 12 previous
corridor waypoints to a clean crafting site. Seven stone picks were crafted
from 21 acquired cobblestone and 14 sticks. The portable crafting table was
placed, reclaimed and returned to its original inventory slot. The survivor
walked back to (-590.41292, 111, -365.49244), with exactly 1,191 stone-pick
uses remaining (274 + 7 × 131), unchanged health 16.64 and food 16. All
unrelated inventory and equipment remained intact.

The [retool checkpoint](../tests/scenarios/survival-natural-nether-retool-after-expiry-checkpoint.txt)
passed two cold boots with all 38 exact inventory/equipment entries, the
Nether position, health and the air cell left by the reclaimed crafting
table. The 33 corrected archives loaded in 3.8278303 s and 379.8211 ms on
published manifest `d8932ebf049d17de` (source
`2457084c95a532e6121e090549684b00f555acd1`, not a new build of main).
Fixture SHA-256:
`3BEEF00AC70E041BAA3F31D9D4AC75C8D1C04031FB6C39B5F6C023FCD98ED9F2`.
The stopped save, 52 world hashes, 33 archive hashes, action logs and
replay log are preserved at
`cache/handoffs/cos-2683-nether-retool-after-expiry-save/`. The expiry-only
intermediate save and original corridor save are preserved separately;
both position and exact inventory were unchanged during the natural expiry.
No grants, teleports, world edits, tick-rate changes or difficulty changes
were used. This is headless intermediate progression, not a claim of
fortress arrival or new graphical acceptance.

### Covered approach to the located fortress

The same survivor continued from the preserved retool save through ten
roofed corridor segments, with 260 waypoints and 520 ordinary excavations.
Four stone pickaxes broke naturally at cumulative excavations 12, 143,
274 and 405. The survivor selected acquired replacements through the
inventory and retained 671 stone-pick uses (1,191 minus 520). Health and
food remained 16.64 and 16. The endpoint (-719.41291, 112, -494.49242)
is another 182.43 horizontal blocks closer to the located fortress.

The [fortress approach checkpoint](../tests/scenarios/survival-natural-nether-fortress-approach-checkpoint.txt)
passed two cold boots with all 38 exact inventory/equipment entries,
position, health and all 520 excavated cells. The 33 corrected archives
loaded in 31.8089109 s and 431.9938 ms using published manifest
`d8932ebf049d17de` (source `2457084c95a532e6121e090549684b00f555acd1`,
not a new build of main). Fixture SHA-256
`6D2D1A1973F4F3AD572F68C9A884D646EA2EDB9A150CCF242DDF0393D7517BFA`.
The stopped save, 55 world hashes, 33 archive hashes, route, surveys,
tool transitions and replay log are preserved at
`cache/handoffs/cos-2683-nether-fortress-approach-save/`. The source save
rehashes unchanged. No grants, teleports, world edits or difficulty
changes were used. Fortress arrival and End progression remain open.

### Natural corridor beside the fortress start

Seven more roofed segments from the approach save produced 189 waypoints
and 378 excavations. Three picks broke at excavations 16, 147 and 278;
293 stone-pick uses remain. The survivor reached
(-813.49230, 112, -589.41232), 26.23 horizontal blocks from the located
fortress start, a gain of 133.64 blocks. Health 16.64 and food 16 remained
unchanged. This is a position above the structure, not fortress entry.

The initial exact-inventory replay failed on slot 25 because a loose
blackstone item was naturally collected on rejoin (42 became 43). A separate
survey copy and the stopped two-boot replay independently showed this exact
one-item increase in saved player NBT; all other inventory entries,
position, health and food were unchanged. Both failed inventory assertions
and the original save are retained. The stopped replay with the acquired
item is the next continuous save; no inventory edits were made.

The [stabilized checkpoint](../tests/scenarios/survival-natural-nether-fortress-nearby-stable-checkpoint.txt)
passed both cold boots, with all 38 exact inventory/equipment entries and
all 378 excavated cells. The 33 corrected archives loaded in 3.2710646 s
and 362.136 ms on published manifest `d8932ebf049d17de` (source
`2457084c95a532e6121e090549684b00f555acd1`, not a fresh build of main).
Fixture SHA-256 `54E7D2C83A9256B5CC2146BE71FB19B153238B685670F2BCB43A04DC3F6EFD88`.
The stopped stable save, 55 world hashes, 33 archive hashes, route and
replay log are in `cache/handoffs/cos-2683-nether-fortress-nearby-stable-save/`.

A read-only survey from the same stopped player position sampled 220
loaded blocks and confirmed five nether-brick floors with two clear cells
above: (-821, 67, -597), (-829, 79, -597), (-813, 67, -597),
(-821, 67, -605) and (-821, 67, -589). The survey report and logs are
preserved with the stable save. No movement, grants, teleports, world edits
or difficulty changes were used in the survey; the stable source rehashes
unchanged. Descent and entry into the generated fortress remain open.

On a separate real-client diagnostic copy of the earlier retool save,
both inventory observations matched all ten picks and their durability,
armor, position and server inventory. The unlit terrain screenshot failed
the framebuffer brightness threshold. A later inventory screen rendered
the four-torch recipe; stopped NBT confirmed the naturally crafted torches
and one loose netherrack stack picked up, with unrelated equipment intact.
The diagnostic source was not adopted into the natural continuation.
Screenshots and reports are in
`cache/handoffs/cos-2683-nether-retool-client-evidence/`. Illuminated terrain
acceptance remains open; the shared graphical client slot was occupied.

### Natural descent onto the generated fortress floor

The original survivor descended from Y112 to the previously surveyed fortress
floor at (-829, 79, -597) using 50 ordinary movement waypoints and 130 block
excavations through basalt, blackstone and netherrack. The first trial stopped
after two steps when its planned roof overlapped an earlier excavation; the
immutable starting save was unchanged. The corrected planner excludes prior
excavations from subsequent roof, floor and side support checks. The final
step entered the pre-existing air cells above the generated nether bricks at
(-829, 78, -597), rather than creating a substitute floor. The final position
is (-828.42372, 79, -596.50119). Health 16.64 and food 16 remain unchanged;
one worn stone pick broke naturally and 163 stone-pick uses remain. No grants,
teleports, world edits or difficulty changes were used.

The stopped player NBT independently matches the live result's entire 38-entry
inventory, position, health and food. The [fortress descent checkpoint](../tests/scenarios/survival-natural-nether-fortress-descent-v2-checkpoint.txt)
passed two cold boots, including the original generated brick floor and clear
standing/head cells, all 130 excavated cells, the complete inventory and armor.
All 33 corrected packages loaded in 1.0782544 s and 403.8212 ms using published
manifest `d8932ebf049d17de` (source
`2457084c95a532e6121e090549684b00f555acd1`, not a fresh main build).
Fixture SHA-256 `7F5C72350673029942EA41C4E864075332BFC144107F88E292C5742373590B58`.
The stopped save, 55 verified world hashes, 33 archive hashes, full route,
failed initial experiment and replay log are preserved in
`cache/handoffs/cos-2683-nether-fortress-descent-v2-save/`.

This establishes headless entry onto an actual generated fortress floor.
Natural blaze rods, pearls, the stronghold, dragon and End ship remain open.
The separate real-client lighting check could not start because the shared
graphical client slot was occupied; no new graphical acceptance is claimed.

### Generated blaze spawner approach

On separate diagnostic copies of the immutable fortress entry, an observed
three-wide nether-brick passage contained 105 walkable Y79 floor cells (and
one Y80 brick landing). The survivor traversed 33 waypoints on that passage
without health or inventory loss; the server observed seven blazes within
24 blocks at the entry and two wither skeletons further along. A clientbound
packet capture independently observed seven native blaze spawn anchors and
two native wither skeletons. Read-only terrain sampling located the actual
generated spawner at (-843, 76, -590), beneath the rock roof, with a group of
four blazes in its chamber. The exploratory walk was diagnostic only; the
accepted continuous branch resumes the unchanged fortress entry save.

On that branch the survivor walked and mined a protected approach with 19
ordinary waypoints and 32 basalt excavations, reaching (-840.49242, 80,
-589.58709) above the generated spawner. The worn stone pick broke naturally;
131 stone mining uses remain. Health 16.64 and food 16 are unchanged. The
stopped NBT confirms the exact live inventory except for one basalt picked up
between the final live observation (six in slot 28) and shutdown (seven).
The original observation is retained alongside the stopped-state result.

The [spawner approach checkpoint](../tests/scenarios/survival-natural-fortress-spawner-approach-checkpoint.txt)
passed two cold boots with the exact stopped inventory, health, food, armor,
position, all 32 cleared cells, untouched generated spawner and intact staging
floor. All 33 corrected packages loaded in 358.2824 ms and 316.6548 ms, using
published manifest `d8932ebf049d17de` (source
`2457084c95a532e6121e090549684b00f555acd1`, not a new main build).
Fixture SHA-256 `271B095E715CEF251AE755766022D80A38744975B628F11853A828E5C6377968`.
The stopped save, 55 world hashes, 33 archive hashes, surveys, packet-derived
spawn observations and replay log are retained at
`cache/handoffs/cos-2683-fortress-spawner-approach-save/`.
Combat, loot, the remainder of E8 and new graphical acceptance remain open.

### Real-client crafting and protected blaze chamber approach

The isolated Java 26.3 companion joined the original survivor at the spawner
approach, accepted the required resource pack, loaded terrain, and matched the
server's full inventory and health. Normal inventory screen clicks used the
acquired coal and stick to craft four torches and freed inventory slot 29.
Inspected screenshots `natural-spawner-inventory.png` and
`natural-spawner-torch-recipe.png` show the equipped gold armor, acquired
inventory, and four-torch recipe. The actual crafting result was verified in
stopped player NBT, with 55 world hashes and 33 archive hashes retained in
`cache/handoffs/cos-2683-fortress-spawner-client-crafted-save/`.
Two graphical wall-placement attempts did not consume a torch before
shutdown, including one with a confirmed adjacent empty cell and support
face. This input/timing discrepancy is tracked separately in #3131. An
explicit ordinary bot placement at the same wall later consumed exactly one
torch and the placed east-facing wall torch persisted on restart; the initial
immediate observation was too early.

On a diagnostic copy, the survivor mined three cells and dropped four blocks
into the actual generated spawner chamber at Y76, consuming the last acquired
golden apple. The initial live health was 20; stopped NBT recorded 18.144
health and one additional damage on each gold armor piece. Native blaze
packet anchors and ordinary sword attacks confirmed damage (20 to 17.56 and
20 to 15 on two blazes), but the unprotected player fell to 5.576 health before
a kill. That combat attempt stopped without a death and was not adopted.

The accepted route resumed the immutable real-client crafted save, placed the
wall torch by ordinary interaction, and mined a separate sheltered approach
with seven waypoints and 15 excavations to (-842, 77, -594), leaving the
generated copper-bar boundary and spawner intact. The last acquired apple
was consumed before opening the shelter. The survivor reached full health and
food, with 116 stone-pick uses remaining. A diagnostic firing-opening attempt
could not reach the nearest blaze and retreated before dying; no loot was
obtained. The accepted branch instead walked five ordinary retreat waypoints
to (-840.50017, 80, -591.67020), picked up one remaining basalt, and saved in
solid cover with full health, full food and 36 exact inventory entries.

The [shelter retreat checkpoint](../tests/scenarios/survival-natural-fortress-blaze-shelter-retreat-checkpoint.txt)
passed two cold boots with the exact stopped inventory, health, food, position,
all 15 excavations, intact generated spawner and bars, and persistent wall
torch. The 33 corrected packages loaded in 907.9725 ms and 397.5566 ms on
published manifest `d8932ebf049d17de` (source
`2457084c95a532e6121e090549684b00f555acd1`, not a new main build).
Fixture SHA-256 `74CEBDCA5FD2E5B7EA440FECD3E17B46C0A93286C558AA0B73C85CF386AA53AE`.
The safe continuation and replay log are in
`cache/handoffs/cos-2683-fortress-blaze-shelter-retreat-save/`; the crafting,
chamber and combat diagnostic saves/logs are retained separately. Actual rod
pickup, pearls, the stronghold, dragon, gateway, End ship and complete
real-client acceptance remain open.

### Naturally mined fortress gold

The prior terrain surveys identified a generated eight-block Nether gold
vein nine blocks from the protected retreat. The same survivor used 14
ordinary waypoints and 27 excavations, including all eight gold ore blocks,
to reach (-843.83653, 77, -582.53035). The excavation checks required solid
floors and roofs, protected side walls, and no adjacent lava or fire. The
survivor picked up 32 gold nuggets, kept full health and food, and retained
89 stone-pick uses. No grants, artificial spawning, teleports, mode changes
or difficulty changes were used. The stopped player inventory matched the
live observation exactly; the retreat source remained unchanged.

The [gold vein checkpoint](../tests/scenarios/survival-natural-fortress-gold-vein-checkpoint.txt)
passed two cold boots, including the exact 37 inventory entries, full health
and food, all 27 excavations, the intact generated spawner and staging floor.
All 33 corrected packages loaded in 396.4121 ms and 362.4833 ms using
published manifest `d8932ebf049d17de` (source
`2457084c95a532e6121e090549684b00f555acd1`, not a new main build).
Fixture SHA-256 `D3A753E5DB18B373D42BA58448341726221D3D0D3DBA3C965B3B64CE4F982588`.
The verified 55-file world and 33-archive manifests, route driver, original
observations and replay log are retained in
`cache/handoffs/cos-2683-fortress-gold-vein-save/`. The acquired nuggets are
available for crafting and bartering; no successful barter or rod pickup
has been established yet.

### Gold ingots from the natural vein

The original survivor placed the acquired portable crafting table on the
protected vein floor at (-844, 77, -585) and crafted three gold ingots from
27 of the 32 naturally mined nuggets using ordinary inventory clicks. Five
nuggets remain. The table remains in the sheltered passage until inventory
space is available; no equipment or resources were discarded. The survivor
retained 89 stone-pick uses, health 20 and food 20.

The [gold crafting checkpoint](../tests/scenarios/survival-natural-fortress-gold-craft-v2-checkpoint.txt)
passed two cold boots with 38 exact inventory entries, the generated spawner,
the placed crafting table, the staging floor, and the other 26 excavated cells
still clear. All 33 corrected packages loaded in 931.3817 ms and 693.4977 ms
using the same published manifest `d8932ebf049d17de`, source
`2457084c95a532e6121e090549684b00f555acd1` (not a fresh main build).
Fixture SHA-256 `E7747352BC2173288BEC631076F8D453D769AD2AD6BC40D5CFACBC2B53F92070`.
The stopped save, exact 55 world and 33 archive hashes, live crafting logs,
and restart log are preserved at
`cache/handoffs/cos-2683-fortress-gold-craft-v2-save/`.
Barter, actual rod and pearl pickup, subsequent progression, and complete
real-client acceptance remain open.
